#![cfg(test)]

use std::collections::{BTreeMap, BTreeSet};
use std::fs::{self, OpenOptions};
use std::io::Write;
use std::os::unix::fs::PermissionsExt;
use std::path::{Path, PathBuf};

use af_boundary::binding::{self, Binding};
use af_boundary::repo;
use af_boundary::snapshot::{FORMAT as SNAPSHOT_FORMAT, RawStatus, Snapshot};
use af_core::ledger::{Record, seal_genesis, seal_next, sha256_hex};
use af_core::record::{ExitSource, Payload};
use af_core::{Blocked, Decision};
use af_host::Host;
use af_host::event::{EventKind, HostEvent, Tool, ToolClass};
use af_install::kitjson::KitRecord;
use serde_json::{Map, Value, json};

use crate::diag::{
    self, BinaryDigestSource, CollectorDraft, ConsumedBy, EventDraft, LedgerReadErrorCode,
    LedgerReadState, MetricsMeta, ReadSource, ReasonCode, RuntimeMeta, VerdictCategory,
};
use crate::diag_state::{self, HostAbsenceVerdict, RecoveryClassification, RootCause};
use crate::diag_store::{
    self, GLOBAL_MAX_BYTES, GLOBAL_MAX_EVENTS, HEAD_KEEP, MAX_META_BYTES, MAX_STREAMS_LRU,
    MAX_TIMEOUT_SPOOL_BYTES, Meta, OrderedStreams, StreamMeta, TAIL_KEEP, TIMEOUT_SENTINEL,
    UNASSOCIATED_MIN_TAIL, UNASSOCIATED_STREAM, WriteBatchCtx,
};
use crate::interp::Ledger;

struct TempDir(PathBuf);

impl TempDir {
    fn new(prefix: &str) -> Self {
        let base = fs::canonicalize(std::env::temp_dir()).unwrap_or_else(|_| std::env::temp_dir());
        let dir = base.join(format!(
            "af-diag-test-{prefix}-{}-{}",
            std::process::id(),
            diag::uuidv4()
        ));
        let _ = fs::remove_dir_all(&dir);
        fs::create_dir_all(&dir).unwrap();
        Self(dir)
    }

    fn path(&self) -> &Path {
        &self.0
    }
}

impl Drop for TempDir {
    fn drop(&mut self) {
        let _ = fs::remove_dir_all(&self.0);
    }
}

struct FaultGuard;

impl FaultGuard {
    fn set(fault: &str) -> Self {
        diag_store::set_test_fault(Some(fault));
        Self
    }
}

impl Drop for FaultGuard {
    fn drop(&mut self) {
        diag_store::set_test_fault(None);
    }
}

struct MaxEventsGuard;

impl MaxEventsGuard {
    fn set(limit: u64) -> Self {
        diag_store::set_test_max_run_events(Some(limit));
        Self
    }
}

impl Drop for MaxEventsGuard {
    fn drop(&mut self) {
        diag_store::set_test_max_run_events(None);
    }
}

struct BudgetGuard;

impl BudgetGuard {
    fn set(ms: u64) -> Self {
        diag_store::set_test_budget_ms(Some(ms));
        Self
    }
}

impl Drop for BudgetGuard {
    fn drop(&mut self) {
        diag_store::set_test_budget_ms(None);
    }
}

fn is_valid_uuidv4(s: &str) -> bool {
    let b = s.as_bytes();
    b.len() == 36
        && b.iter().enumerate().all(|(i, c)| match i {
            8 | 13 | 18 | 23 => *c == b'-',
            _ => c.is_ascii_digit() || (b'a'..=b'f').contains(c),
        })
        && b[14] == b'4'
        && matches!(b[19], b'8' | b'9' | b'a' | b'b')
}

fn sample_draft(stream: &str, run: Option<&str>, hook: &str, reason: ReasonCode) -> EventDraft {
    EventDraft {
        stream: stream.to_owned(),
        parent_seq: None,
        parent_stream: None,
        correlation_key: diag::uuidv4(),
        hook_invocation_id: (hook != "none").then(diag::uuidv4),
        ts: diag::now_rfc3339_ns(),
        monotonic_ns: Some(42),
        run_alias: run.map(str::to_owned),
        task: None,
        attempt: None,
        invocation: None,
        host_session_id: None,
        session_generation: None,
        hook_name: hook.to_owned(),
        event_kind: if hook == "none" {
            "none".to_owned()
        } else {
            "post_tool".to_owned()
        },
        fact_kind: None,
        spool_line: None,
        verdict_category: VerdictCategory::Observed,
        reason_code: reason,
        runtime: RuntimeMeta {
            binary_path: Some("/usr/local/bin/af".to_owned()),
            binary_version: crate::VERSION.to_owned(),
            binary_sha256: None,
            binary_digest_source: BinaryDigestSource::Unavailable,
            host_kind: "claude".to_owned(),
            host_version: None,
            outcome: Some("Allow".to_owned()),
            exit_code: Some(0),
        },
        ledger_read_state: LedgerReadState::NotAttempted,
        ledger_read_error: None,
        ledger_snapshot: None,
        state_diagnosis: None,
        metrics: MetricsMeta::default(),
    }
}

fn write_single_event(
    diag_dir: &Path,
    stream: &str,
    run: Option<&str>,
    ts: &str,
) -> diag_store::WriteOutcome {
    let mut ev =
        sample_draft(stream, run, "pending-render", ReasonCode::AlreadyHanded).to_v1_value();
    ev["ts"] = json!(ts);
    let ctx = WriteBatchCtx {
        diag_dir,
        stream,
        run_alias: run,
        hook_name_for_timeout: "pending-render",
        corr_key_for_timeout: "00000000-0000-4000-8000-000000000001",
        ts_now: ts,
        is_hook_path: true,
    };
    diag_store::write_hook_or_cli_batch(&ctx, std::slice::from_mut(&mut ev), &diag::uuidv4)
}

fn rec(
    run: &str,
    kind: &str,
    payload: Value,
    task: Option<&str>,
    attempt: Option<u64>,
) -> Map<String, Value> {
    let mut r = json!({
        "ts": "2026-11-22T00:00:00Z",
        "type": kind,
        "run": run,
        "schema": 1,
        "actor": {"kind": "controller"},
        "payload": payload,
    });
    if let Some(t) = task {
        r["task"] = json!(t);
    }
    if let Some(a) = attempt {
        r["attempt"] = json!(a);
    }
    r.as_object().cloned().unwrap()
}

fn seal_list(run: &str, list: &[Map<String, Value>]) -> Vec<u8> {
    let created = rec(
        run,
        "run.created",
        json!({
            "kit_version": crate::VERSION,
            "render_format": "r",
            "pricing_digest": "d",
            "prompt_protocol_digest": "d",
            "providers": [],
            "host_compat": {"host": "claude", "registered": true, "roles": []},
            "enforcement": "none",
            "integration_base_oid": "b0",
            "cost": {"coverage": "c"},
            "security_digest": "S"
        }),
        None,
        None,
    );
    let mut bytes = seal_genesis(run, created).unwrap();
    for item in list {
        let line = seal_next(&bytes, run, item.clone()).unwrap();
        bytes.extend_from_slice(&line);
    }
    bytes
}

struct VecLedger {
    run: String,
    bytes: Vec<u8>,
    records: Vec<Record>,
    fail_on_kind: Option<&'static str>,
}

impl VecLedger {
    fn new(run: &str, list: &[Map<String, Value>]) -> Self {
        let bytes = seal_list(run, list);
        let records = af_core::read(&bytes, run).ledger.records;
        Self {
            run: run.to_owned(),
            bytes,
            records,
            fail_on_kind: None,
        }
    }
}

impl Ledger for VecLedger {
    fn records(&self) -> &[Record] {
        &self.records
    }

    fn push(&mut self, mut record: Map<String, Value>) -> Result<u64, crate::interp::Fail> {
        if self
            .fail_on_kind
            .is_some_and(|k| record.get("type").and_then(Value::as_str) == Some(k))
        {
            return Err(("injected append failure".to_owned(), 1));
        }
        record.insert("run".into(), json!(self.run));
        let line = seal_next(&self.bytes, &self.run, record).unwrap();
        self.bytes.extend_from_slice(&line);
        self.records = af_core::read(&self.bytes, &self.run).ledger.records;
        Ok(self.records.last().map_or(0, |r| r.seq))
    }

    fn write(&self, _subdir: &str, _name: &str, _bytes: &[u8]) -> Result<(), crate::interp::Fail> {
        Ok(())
    }
}

fn empty_snapshot() -> Snapshot {
    Snapshot {
        format: SNAPSHOT_FORMAT,
        head: None,
        reflog_len: 0,
        status: Some(BTreeMap::new()),
        security: "s".into(),
        surface: BTreeMap::new(),
        failure: None,
        raw_status: RawStatus::default(),
    }
}

#[test]
fn v1_schema_uuidv4_and_sanitization_match_contract() {
    let mut seen = BTreeSet::new();
    for _ in 0..32 {
        let id = diag::uuidv4();
        assert!(is_valid_uuidv4(&id), "invalid uuidv4: {id}");
        assert!(seen.insert(id));
    }

    let s = sample_draft(
        "runs/019352e4-1234-789a-bcde-f0123456789a",
        Some("019352e4-1234-789a-bcde-f0123456789a"),
        "bind-host-worktree",
        ReasonCode::RenderHanded,
    );
    let val = s.to_v1_value();
    let obj = val.as_object().unwrap();
    for key in [
        "schema",
        "event_seq",
        "parent_seq",
        "parent_stream",
        "correlation_key",
        "hook_invocation_id",
        "ts",
        "monotonic_ns",
        "run_alias",
        "task",
        "attempt",
        "invocation",
        "host_session_id",
        "session_generation",
        "hook_name",
        "event_kind",
        "fact_kind",
        "spool_line",
        "verdict_category",
        "reason_code",
        "runtime",
        "ledger_read_state",
        "ledger_read_error",
        "ledger_snapshot",
        "state_diagnosis",
        "metrics",
    ] {
        assert!(obj.contains_key(key), "missing key {key}");
    }
    assert_eq!(obj["schema"], json!(1));
    assert!(obj["ts"].as_str().unwrap().ends_with('Z'));

    let long_utf8 = "가".repeat(30);
    assert_eq!(
        diag::sanitize_session_id(Some(&long_utf8)),
        Some("[session_id:malformed]".to_owned())
    );
    assert_eq!(
        diag::sanitize_session_id(Some(&"a".repeat(129))),
        Some("[session_id:oversized]".to_owned())
    );
    assert!(diag::sanitize_host_version(Some(&long_utf8)).is_none());
    let mixed = format!("sess_ok_\x07\x1b_{}", "a".repeat(80));
    let sanitized = diag::sanitize_session_id(Some(&mixed)).unwrap();
    assert!(sanitized.len() <= 64);
    assert!(!sanitized.contains('\x07'));
    assert_eq!(
        diag::sanitize_session_id(Some("sk-ant-api03-1234567890abcdefghijklmnop")),
        Some("[session_id:secret_shaped]".to_owned())
    );
    assert_eq!(
        diag::sanitize_host_version(Some("Bearer sk-ant-api03-1234567890abcdefghij")),
        Some("[host_version:masked]".to_owned())
    );

    let rt = diag::runtime_meta(None, "claude", Some("2.1.3"), None, None);
    #[cfg(not(target_os = "linux"))]
    {
        assert_eq!(rt.binary_digest_source, BinaryDigestSource::Unavailable);
        assert!(rt.binary_sha256.is_none());
    }
    assert_eq!(rt.host_version.as_deref(), Some("2.1.3"));
}

#[test]
fn ledger_read_errors_map_all_parser_branches_without_quoting_raw_text() {
    let run = "019352e4-1234-789a-bcde-f0123456789a";
    let genesis = seal_list(run, &[]);

    let assert_case =
        |bytes: &[u8], code: LedgerReadErrorCode, line: Option<u64>, sf: Option<u64>| {
            let read = af_core::read(bytes, run);
            let mapped = diag::map_ledger_read_error(bytes, &read).unwrap();
            assert_eq!(mapped.code, code, "detail={:?}", read.error);
            assert_eq!(mapped.line, line);
            assert_eq!(mapped.schema_found, sf);
            let v = serde_json::to_value(&mapped).unwrap();
            assert_eq!(v.as_object().unwrap().len(), 3);
        };

    assert_case(b"", LedgerReadErrorCode::EmptyLedger, Some(1), None);
    assert_case(
        b"{\"schema\":1}",
        LedgerReadErrorCode::NonCanonical,
        Some(1),
        None,
    );
    assert_case(b"\n", LedgerReadErrorCode::BlankLine, Some(1), None);
    assert_case(b"   \n", LedgerReadErrorCode::CorruptJson, Some(1), None);
    assert_case(b"123\n", LedgerReadErrorCode::CorruptJson, Some(1), None);
    assert_case(
        b"{\"schema\":2}\n",
        LedgerReadErrorCode::SchemaAhead,
        Some(1),
        Some(2),
    );
    assert_case(
        b"{ \"schema\": 1 }\n",
        LedgerReadErrorCode::NonCanonical,
        Some(1),
        Some(1),
    );

    let bad_seq = format!(
        "{{\"actor\":{{\"kind\":\"controller\"}},\"hash\":\"h\",\"payload\":{{}},\"prev_hash\":\"p\",\"run\":\"{run}\",\"schema\":1,\"seq\":9,\"ts\":\"t\",\"type\":\"note\"}}\n"
    );
    assert_case(
        bad_seq.as_bytes(),
        LedgerReadErrorCode::NonContiguousSeq,
        Some(1),
        Some(1),
    );

    let bad_prev = format!(
        "{{\"actor\":{{\"kind\":\"controller\"}},\"hash\":\"h\",\"payload\":{{}},\"prev_hash\":\"wrong\",\"run\":\"{run}\",\"schema\":1,\"seq\":1,\"ts\":\"t\",\"type\":\"run.created\"}}\n"
    );
    assert_case(
        bad_prev.as_bytes(),
        LedgerReadErrorCode::PrevHashMismatch,
        Some(1),
        Some(1),
    );

    let seal_raw = |mut obj: Map<String, Value>| -> Vec<u8> {
        let h = sha256_hex(&af_core::ledger::canonical(&Value::Object(obj.clone())));
        obj.insert("hash".into(), json!(h));
        let mut out = af_core::ledger::canonical(&Value::Object(obj));
        out.push(b'\n');
        out
    };
    let mut base_unsealed = json!({
        "actor": {"kind": "controller"},
        "payload": {"text": "x"},
        "prev_hash": "0".repeat(64),
        "run": run,
        "seq": 1,
        "ts": "t",
        "type": "note"
    })
    .as_object()
    .cloned()
    .unwrap();
    let no_schema = seal_raw(base_unsealed.clone());
    assert_case(
        &no_schema,
        LedgerReadErrorCode::UnsupportedSchema,
        Some(1),
        None,
    );
    base_unsealed.insert("schema".into(), json!(-1));
    let neg_schema = seal_raw(base_unsealed.clone());
    assert_case(
        &neg_schema,
        LedgerReadErrorCode::UnsupportedSchema,
        Some(1),
        None,
    );
    base_unsealed.insert("schema".into(), json!(0));
    let zero_schema = seal_raw(base_unsealed);
    assert_case(
        &zero_schema,
        LedgerReadErrorCode::UnsupportedSchema,
        Some(1),
        Some(0),
    );

    let mut wrong_run = rec(
        "019352e4-1234-789a-bcde-ffffffffffff",
        "note",
        json!({"text": "hi"}),
        None,
        None,
    );
    wrong_run.insert("ts".into(), json!("t"));
    let mut bad_bytes = genesis.clone();
    let bad_line = seal_next(&genesis, run, {
        let mut obj: Map<String, Value> = serde_json::from_slice(&genesis).unwrap();
        obj.insert("seq".into(), json!(2));
        obj.insert("run".into(), json!("019352e4-1234-789a-bcde-ffffffffffff"));
        obj
    });
    let _ = bad_line;

    let mut l_bytes = genesis.clone();
    let compact_rec = rec(
        run,
        "session.compacting",
        json!({"session_id": "s1", "trigger": "auto", "line": 0}),
        None,
        None,
    );
    let second = seal_next(&l_bytes, run, compact_rec.clone()).unwrap();
    l_bytes.extend_from_slice(&second);
    let mut obj2: Value = serde_json::from_slice(&second).unwrap();
    obj2["hash"] = json!("0000000000000000000000000000000000000000000000000000000000000000");
    let mut canon2 = af_core::ledger::canonical(&obj2);
    canon2.push(b'\n');
    let mut hash_mismatch = genesis.clone();
    hash_mismatch.extend_from_slice(&canon2);
    assert_case(
        &hash_mismatch,
        LedgerReadErrorCode::HashMismatch,
        Some(2),
        Some(1),
    );

    let mut v_ng: Value = json!({
        "actor": {"kind": "controller"},
        "payload": {"session_id": "s1", "trigger": "auto", "line": 0},
        "prev_hash": "0".repeat(64),
        "run": run,
        "schema": 1,
        "seq": 1,
        "ts": "t",
        "type": "session.compacting"
    });
    let h_ng = sha256_hex(&af_core::ledger::canonical(&v_ng));
    v_ng["hash"] = json!(h_ng);
    let mut bytes_ng = af_core::ledger::canonical(&v_ng);
    bytes_ng.push(b'\n');
    let _ = compact_rec;
    assert_case(
        &bytes_ng,
        LedgerReadErrorCode::MissingGenesis,
        Some(1),
        Some(1),
    );

    let _ = wrong_run;
    let _ = &mut bad_bytes;
}

#[test]
fn meta_json_worst_case_fits_under_4096_bytes_and_evicts_lru_on_15th_stream() {
    let mut streams = OrderedStreams::default();
    for i in 0..MAX_STREAMS_LRU {
        streams.touch_or_insert(
            format!("runs/019352e4-1234-789a-bcde-{i:012x}"),
            StreamMeta {
                next_seq: u64::MAX,
                evicted_min_seq: u64::MAX,
                evicted_max_seq: u64::MAX,
                evicted_count: u64::MAX,
                reentry_floor_seq: Some(u64::MAX),
                prior_gap_unknown: false,
            },
        );
    }
    let meta = Meta {
        global_seq_floor: u64::MAX,
        unsequenced_drops: u64::MAX,
        timeout_drops_unknown: true,
        total_bytes_cached: u64::MAX,
        total_events_cached: u64::MAX,
        last_drain_id: Some(format!("sha256:{}", "f".repeat(64))),
        streams,
        overflow_evicted_count: u64::MAX,
    };
    let serialized = serde_json::to_vec(&meta).unwrap();
    assert!(
        serialized.len() <= MAX_META_BYTES,
        "worst case meta {} > {}",
        serialized.len(),
        MAX_META_BYTES
    );

    let tmp = TempDir::new("lru-15");
    let diag_dir = diag_store::diag_root(tmp.path());
    for i in 0..=MAX_STREAMS_LRU {
        let run = format!("019352e4-1234-789a-bcde-{i:012x}");
        let stream = format!("runs/{run}");
        let out = write_single_event(&diag_dir, &stream, Some(&run), "2026-11-22T00:00:00Z");
        assert_eq!(out.assigned_seqs.len(), 1);
    }
    let first_run = format!("019352e4-1234-789a-bcde-{:012x}", 0usize);
    let diag_first = diag_store::read_stream_diagnostics(tmp.path(), &format!("runs/{first_run}"));
    assert!(diag_first.lost_count_unknown);
    assert!(diag_first.gap_range.is_none());
}

#[test]
fn timeout_spool_drain_a1_a2_a3_boundaries_and_overflow_accounting() {
    let tmp = TempDir::new("drain-a1");
    let diag_dir = diag_store::diag_root(tmp.path());
    fs::create_dir_all(&diag_dir).unwrap();
    let batch_line = diag_store::make_timeout_spool_line(
        "2026-11-22T01:00:00Z",
        None,
        "pending-render",
        "00000000-0000-4000-8000-000000000010",
    );
    let dl = std::time::Instant::now() + std::time::Duration::from_secs(2);
    diag_store::record_timeout_spool(&diag_dir, &batch_line, dl).unwrap();

    {
        let _fault = FaultGuard::set("draining.before_body_fsync");
        let res = write_single_event(&diag_dir, UNASSOCIATED_STREAM, None, "2026-11-22T01:00:01Z");
        assert!(res.dropped_io || res.assigned_seqs.is_empty());
    }
    {
        let _fault = FaultGuard::set("draining.before_unlink");
        let _ = write_single_event(&diag_dir, UNASSOCIATED_STREAM, None, "2026-11-22T01:00:02Z");
    }
    {
        let _fault = FaultGuard::set("draining.after_unlink_before_clear");
        let _ = write_single_event(&diag_dir, UNASSOCIATED_STREAM, None, "2026-11-22T01:00:03Z");
    }

    let ok1 = write_single_event(&diag_dir, UNASSOCIATED_STREAM, None, "2026-11-22T01:00:04Z");
    assert_eq!(ok1.assigned_seqs.len(), 1);

    diag_store::record_timeout_spool(&diag_dir, &batch_line, dl).unwrap();
    let ok2 = write_single_event(&diag_dir, UNASSOCIATED_STREAM, None, "2026-11-22T01:00:05Z");
    assert_eq!(ok2.assigned_seqs.len(), 1);
    let d_a1 = diag_store::read_stream_diagnostics(tmp.path(), UNASSOCIATED_STREAM);
    assert_eq!(d_a1.dropped_count, 2);
    assert!(!d_a1.dropped_count_unknown);

    let tmp_a2 = TempDir::new("drain-a2");
    let dir_a2 = diag_store::diag_root(tmp_a2.path());
    fs::create_dir_all(&dir_a2).unwrap();
    let mut padded_line =
        b"{\"ts\":\"2026-11-22T00:00:00Z\",\"run\":null,\"hook\":\"h\",\"corr\":\"c\",\"pad\":\""
            .to_vec();
    while padded_line.len() < 126 {
        padded_line.push(b'x');
    }
    padded_line.extend_from_slice(b"\"}\n");
    assert_eq!(padded_line.len(), 129);
    let mut spool_bytes = Vec::new();
    while spool_bytes.len() + 129 <= 4064 {
        spool_bytes.extend_from_slice(&padded_line);
    }
    if spool_bytes.len() >= 4 {
        let len = spool_bytes.len();
        spool_bytes[len - 4] = b'y';
    }
    let prefix_3840: Vec<u8> = std::iter::repeat_n(b"{}\n", 4064 / 3)
        .flatten()
        .copied()
        .collect();
    let mut partial = prefix_3840[..(prefix_3840.len() / 3) * 3].to_vec();
    while partial.len() + 3 <= 4064 {
        partial.extend_from_slice(b"{}\n");
    }
    partial.extend_from_slice(&TIMEOUT_SENTINEL[..15]);
    assert!(partial.len() > 4064 && partial.len() < MAX_TIMEOUT_SPOOL_BYTES);
    fs::write(dir_a2.join(".lock_timeout.jsonl"), &partial).unwrap();
    diag_store::record_timeout_spool(&dir_a2, &batch_line, dl).unwrap();
    let repaired = fs::read(dir_a2.join(".lock_timeout.jsonl")).unwrap();
    assert!(repaired.len() <= MAX_TIMEOUT_SPOOL_BYTES);
    assert!(repaired.ends_with(TIMEOUT_SENTINEL));
    assert_eq!(
        repaired
            .windows(TIMEOUT_SENTINEL.len())
            .filter(|w| *w == TIMEOUT_SENTINEL)
            .count(),
        1
    );
    write_single_event(&dir_a2, UNASSOCIATED_STREAM, None, "2026-11-22T01:00:06Z");
    let d_a2 = diag_store::read_stream_diagnostics(tmp_a2.path(), UNASSOCIATED_STREAM);
    assert!(d_a2.dropped_count_unknown);

    let tmp_nb = TempDir::new("drain-nb");
    let dir_nb = diag_store::diag_root(tmp_nb.path());
    fs::create_dir_all(&dir_nb).unwrap();
    let mut aux_f = OpenOptions::new()
        .create(true)
        .truncate(false)
        .read(true)
        .write(true)
        .open(dir_nb.join(".lock_timeout.lock"))
        .unwrap();
    aux_f.write_all(&[]).unwrap();
    rustix::fs::flock(&aux_f, rustix::fs::FlockOperation::LockExclusive).unwrap();
    let _ = diag_store::record_timeout_spool(&dir_nb, &batch_line, dl);
    rustix::fs::flock(&aux_f, rustix::fs::FlockOperation::Unlock).unwrap();
    write_single_event(&dir_nb, UNASSOCIATED_STREAM, None, "2026-11-22T01:00:06Z");
    let d_nb = diag_store::read_stream_diagnostics(tmp_nb.path(), UNASSOCIATED_STREAM);
    assert_eq!(d_nb.dropped_count, 0);
    assert!(!d_nb.dropped_count_unknown);

    for corrupt_over in [true, false] {
        let tmp_a3 = TempDir::new("drain-a3");
        let dir_a3 = diag_store::diag_root(tmp_a3.path());
        fs::create_dir_all(&dir_a3).unwrap();
        diag_store::record_timeout_spool(&dir_a3, &batch_line, dl).unwrap();
        {
            let _fault = FaultGuard::set("draining.before_unlink");
            let _ = write_single_event(&dir_a3, UNASSOCIATED_STREAM, None, "2026-11-22T01:00:07Z");
        }
        let drain_path = dir_a3.join(".lock_timeout.draining");
        assert!(drain_path.exists());
        let mut f = OpenOptions::new().append(true).open(&drain_path).unwrap();
        if corrupt_over {
            f.write_all(&vec![b'z'; 5000]).unwrap();
        } else {
            f.write_all(b"x").unwrap();
        }
        drop(f);
        let out_a3 = write_single_event(&dir_a3, UNASSOCIATED_STREAM, None, "2026-11-22T01:00:08Z");
        assert_eq!(out_a3.assigned_seqs.len(), 1);
        assert!(!drain_path.exists());
        let d_a3 = diag_store::read_stream_diagnostics(tmp_a3.path(), UNASSOCIATED_STREAM);
        assert_eq!(d_a3.dropped_count, 1);
        assert!(d_a3.dropped_count_unknown);
        let meta_raw: Value =
            serde_json::from_slice(&fs::read(dir_a3.join(".meta.json")).unwrap()).unwrap();
        assert!(meta_raw["last_drain_id"].is_null());
    }
}

#[test]
fn fixture_interrupted_b1_b2_reentry_and_tail_truncate_preserve_contracts() {
    let run_b1 = "019352e4-1234-789a-bcde-00000000b101";
    let stream_b1 = format!("runs/{run_b1}");

    let tmp = TempDir::new("b1");
    let diag_dir = diag_store::diag_root(tmp.path());
    assert_eq!(
        write_single_event(&diag_dir, &stream_b1, Some(run_b1), "2026-11-22T02:00:00Z")
            .assigned_seqs,
        vec![(stream_b1.clone(), 1)]
    );
    {
        let _fault = FaultGuard::set("write.after_meta_before_event");
        let out = write_single_event(&diag_dir, &stream_b1, Some(run_b1), "2026-11-22T02:00:01Z");
        assert!(out.dropped_io);
    }
    let diag_b1 = diag_store::read_stream_diagnostics(tmp.path(), &stream_b1);
    assert_eq!(diag_b1.gap_range, Some([2, 2]));
    assert_eq!(diag_b1.lost_count, 1);
    let after = write_single_event(&diag_dir, &stream_b1, Some(run_b1), "2026-11-22T02:00:02Z");
    assert_eq!(after.assigned_seqs, vec![(stream_b1.clone(), 3)]);
    let events_after = diag_store::read_stream_diagnostics(tmp.path(), &stream_b1).events;
    assert!(events_after.iter().any(|e| {
        e["verdict_category"] == "record_lost" && e["start_seq"] == 2 && e["end_seq"] == 2
    }));
    assert!(events_after.iter().any(|e| e["event_seq"] == 3));

    let setup_b2 = |tmp: &TempDir| {
        let diag_dir = diag_store::diag_root(tmp.path());
        let run0 = "019352e4-1234-789a-bcde-00000000b200";
        let s0 = format!("runs/{run0}");
        for _ in 0..15 {
            write_single_event(&diag_dir, &s0, Some(run0), "2026-11-22T02:00:00Z");
        }
        for i in 1..=MAX_STREAMS_LRU {
            let ri = format!("019352e4-1234-789a-bcde-{i:012x}");
            let si = format!("runs/{ri}");
            for _ in 0..7 {
                write_single_event(&diag_dir, &si, Some(&ri), "2026-11-22T02:00:00Z");
            }
        }
        let mut meta: Meta =
            serde_json::from_slice(&fs::read(diag_dir.join(".meta.json")).unwrap()).unwrap();
        meta.global_seq_floor = 100;
        let meta_bytes = serde_json::to_vec(&meta).unwrap();
        fs::write(diag_dir.join(".meta.json"), meta_bytes).unwrap();
        (diag_dir, run0, s0)
    };

    let tmp_ctl = TempDir::new("b2-ctl");
    let (dir_ctl, run_ctl, s_ctl) = setup_b2(&tmp_ctl);
    let out_ctl = write_single_event(&dir_ctl, &s_ctl, Some(run_ctl), "2026-11-22T02:01:00Z");
    assert_eq!(out_ctl.assigned_seqs, vec![(s_ctl.clone(), 101)]);
    let d_ctl = diag_store::read_stream_diagnostics(tmp_ctl.path(), &s_ctl);
    assert!(d_ctl.lost_count_unknown);
    assert!(d_ctl.gap_range.is_none());
    assert!(
        !d_ctl
            .events
            .iter()
            .any(|e| e["verdict_category"] == "record_lost")
    );

    for point in [
        "reentry.before_gap",
        "reentry.after_gap_before_meta",
        "reentry.after_meta_before_event_102",
    ] {
        let tmp_f = TempDir::new("b2-fault");
        let (dir_f, run_f, s_f) = setup_b2(&tmp_f);
        {
            let _fault = FaultGuard::set("write.after_meta_before_event");
            let _ = write_single_event(&dir_f, &s_f, Some(run_f), "2026-11-22T02:01:00Z");
        }
        {
            let _fault = FaultGuard::set(point);
            let _ = write_single_event(&dir_f, &s_f, Some(run_f), "2026-11-22T02:01:01Z");
        }
        let d_mid = diag_store::read_stream_diagnostics(tmp_f.path(), &s_f);
        assert!(d_mid.lost_count_unknown, "point={point}");
        assert!(d_mid.gap_range.is_none(), "point={point}");
        let rec = write_single_event(&dir_f, &s_f, Some(run_f), "2026-11-22T02:01:02Z");
        assert!(!rec.assigned_seqs.is_empty());
        let d_end = diag_store::read_stream_diagnostics(tmp_f.path(), &s_f);
        let gaps: Vec<(u64, u64)> = d_end
            .events
            .iter()
            .filter(|e| e["verdict_category"] == "record_lost" && e.get("start_seq").is_some())
            .map(|e| {
                (
                    e["start_seq"].as_u64().unwrap(),
                    e["end_seq"].as_u64().unwrap(),
                )
            })
            .collect();
        assert!(
            !gaps.iter().any(|(a, b)| *a <= 100 && *b >= 16),
            "bogus [16..100] gap at {point}: {gaps:?}"
        );
        if point == "reentry.after_meta_before_event_102" {
            assert_eq!(gaps, vec![(101, 101), (102, 102)]);
        } else {
            assert_eq!(gaps, vec![(101, 101)]);
        }
    }
}

#[test]
fn fixture_rotation_head_tail_gap_default_and_two_phase_seam() {
    let _budget = BudgetGuard::set(2000);
    let run = "019352e4-1234-789a-bcde-00000000r001";
    let stream = format!("runs/{run}");
    let seed_stream = |diag_dir: &Path, start_seq: u64, end_seq: u64, ts: &str| {
        let sdir = diag_dir.join("runs").join(run);
        fs::create_dir_all(&sdir).unwrap();
        let spath = sdir.join("events.jsonl");
        let mut buf = fs::read(&spath).unwrap_or_default();
        for seq in start_seq..=end_seq {
            let mut ev = sample_draft(
                &stream,
                Some(run),
                "none",
                ReasonCode::StateTransitionDiagnosed,
            )
            .to_v1_value();
            ev["event_seq"] = json!(seq);
            ev["ts"] = json!(ts);
            let mut s = serde_json::to_vec(&ev).unwrap();
            s.push(b'\n');
            buf.extend_from_slice(&s);
        }
        fs::write(&spath, &buf).unwrap();
        let line_count = buf.split(|b| *b == b'\n').filter(|l| !l.is_empty()).count() as u64;
        let meta_path = diag_dir.join(".meta.json");
        let mut meta: Meta = fs::read(&meta_path)
            .ok()
            .and_then(|b| serde_json::from_slice(&b).ok())
            .unwrap_or_default();
        let mut sm = meta.streams.get(&stream).cloned().unwrap_or_default();
        sm.next_seq = end_seq + 1;
        meta.streams.touch_or_insert(stream.clone(), sm);
        meta.total_events_cached = line_count;
        meta.total_bytes_cached = buf.len() as u64;
        fs::write(&meta_path, serde_json::to_vec(&meta).unwrap()).unwrap();
    };

    let tmp_def = TempDir::new("rot-def");
    let dir_def = diag_store::diag_root(tmp_def.path());
    seed_stream(&dir_def, 1, 4995, "2026-11-22T03:00:00Z");
    for idx in 4996..=5001u64 {
        let out = write_single_event(&dir_def, &stream, Some(run), "2026-11-22T03:00:00Z");
        assert_eq!(out.assigned_seqs, vec![(stream.clone(), idx)]);
    }
    let d1 = diag_store::read_stream_diagnostics(tmp_def.path(), &stream);
    assert_eq!(d1.events.len(), HEAD_KEEP + 1 + TAIL_KEEP);
    assert_eq!(d1.events[HEAD_KEEP]["verdict_category"], "record_lost");
    assert_eq!(d1.events[HEAD_KEEP]["reason_code"], "retention_evicted");
    assert_eq!(d1.events[HEAD_KEEP]["start_seq"], 51);
    assert_eq!(d1.events[HEAD_KEEP]["end_seq"], 4901);
    assert_eq!(d1.events[HEAD_KEEP]["lost_count"], 4851);

    seed_stream(&dir_def, 5002, 9846, "2026-11-22T03:00:01Z");
    for idx in 9847..=9851u64 {
        let out = write_single_event(&dir_def, &stream, Some(run), "2026-11-22T03:00:01Z");
        assert_eq!(out.assigned_seqs, vec![(stream.clone(), idx)]);
    }
    let d2 = diag_store::read_stream_diagnostics(tmp_def.path(), &stream);
    assert_eq!(d2.events.len(), 151);
    assert_eq!(d2.events[50]["start_seq"], 51);
    assert_eq!(d2.events[50]["end_seq"], 9751);
    assert_eq!(d2.events[50]["lost_count"], 9701);
    assert_eq!(d2.events[51]["event_seq"], 9752);
    assert_eq!(d2.events[150]["event_seq"], 9851);

    let tmp_seam = TempDir::new("rot-seam");
    let dir_seam = diag_store::diag_root(tmp_seam.path());
    seed_stream(&dir_seam, 1, 4995, "2026-11-22T03:00:00Z");
    for _ in 4996..=5001u64 {
        write_single_event(&dir_seam, &stream, Some(run), "2026-11-22T03:00:00Z");
    }
    {
        let _limit = MaxEventsGuard::set(349);
        for _ in 0..199 {
            let out = write_single_event(&dir_seam, &stream, Some(run), "2026-11-22T03:00:02Z");
            assert_eq!(out.assigned_seqs.len(), 1);
        }
    }
    let d_seam = diag_store::read_stream_diagnostics(tmp_seam.path(), &stream);
    assert_eq!(d_seam.events.len(), 151);
    assert_eq!(d_seam.events[50]["verdict_category"], "record_lost");
    assert_eq!(d_seam.events[50]["reason_code"], "retention_evicted");
    assert_eq!(d_seam.events[50]["start_seq"], 51);
    assert_eq!(d_seam.events[50]["end_seq"], 5100);
    assert_eq!(d_seam.events[50]["lost_count"], 5050);
    assert_eq!(d_seam.events[51]["event_seq"], 5101);
    assert_eq!(d_seam.events[150]["event_seq"], 5200);
}

#[test]
fn stages_1_to_4_global_eviction_enforces_20000_event_and_50mib_ceilings() {
    let tmp = TempDir::new("evict-global");
    let diag_dir = diag_store::diag_root(tmp.path());
    let now_secs = 1_800_000_000i64;
    let old_ts = "2026-10-01T00:00:00Z";
    let recent_ts = "2026-11-22T00:00:00Z";

    let expired_ended = "019352e4-1234-789a-bcde-eeeeeeee0001";
    let ended_run_dir = tmp
        .path()
        .join("agent-flow")
        .join("runs")
        .join(expired_ended);
    fs::create_dir_all(&ended_run_dir).unwrap();
    let ended_bytes = seal_list(
        expired_ended,
        &[rec(
            expired_ended,
            "run.aborted",
            json!({
                "authorized_by": {"kind": "human", "channel": "chat", "session_id": null, "turn_ref": null},
                "recorded_by": {"kind": "controller"},
                "cause": "user",
                "via": "command"
            }),
            None,
            None,
        )],
    );
    fs::write(ended_run_dir.join("ledger.jsonl"), ended_bytes).unwrap();
    write_single_event(
        &diag_dir,
        &format!("runs/{expired_ended}"),
        Some(expired_ended),
        old_ts,
    );

    let mut unassoc_lines = Vec::new();
    for seq in 1..=2200u64 {
        let mut ev = sample_draft(
            UNASSOCIATED_STREAM,
            None,
            "pending-render",
            ReasonCode::CleanUnboundSession,
        )
        .to_v1_value();
        ev["event_seq"] = json!(seq);
        ev["ts"] = json!(recent_ts);
        let mut s = serde_json::to_vec(&ev).unwrap();
        s.push(b'\n');
        unassoc_lines.extend_from_slice(&s);
    }
    fs::create_dir_all(&diag_dir).unwrap();
    fs::write(diag_dir.join("unassociated.jsonl"), unassoc_lines).unwrap();

    for r in 0..8usize {
        let run = format!("019352e4-1234-789a-bcde-aaaaaaa{r:05x}");
        let rdir = tmp.path().join("agent-flow").join("runs").join(&run);
        fs::create_dir_all(&rdir).unwrap();
        fs::write(rdir.join("ledger.jsonl"), seal_list(&run, &[])).unwrap();
        let sdir = diag_dir.join("runs").join(&run);
        fs::create_dir_all(&sdir).unwrap();
        let mut buf = Vec::new();
        for seq in 1..=3000u64 {
            let mut ev = sample_draft(
                &format!("runs/{run}"),
                Some(&run),
                "none",
                ReasonCode::StateTransitionDiagnosed,
            )
            .to_v1_value();
            ev["event_seq"] = json!(seq);
            ev["ts"] = json!(recent_ts);
            let mut s = serde_json::to_vec(&ev).unwrap();
            s.push(b'\n');
            buf.extend_from_slice(&s);
        }
        fs::write(sdir.join("events.jsonl"), buf).unwrap();
    }

    diag_store::evict_global_on_write_exit(tmp.path(), now_secs, recent_ts, &diag::uuidv4);

    assert!(!diag_dir.join("runs").join(expired_ended).exists());
    let u_scan = diag_store::scan_stream_file(&diag_dir.join("unassociated.jsonl"));
    assert!(u_scan.lines.len() <= UNASSOCIATED_MIN_TAIL + 1);

    let mut total_events = u_scan.lines.len() as u64;
    let mut total_bytes =
        u_scan.bytes + fs::metadata(diag_dir.join(".meta.json")).map_or(0, |m| m.len());
    for r in 0..8usize {
        let p = diag_dir
            .join("runs")
            .join(format!("019352e4-1234-789a-bcde-aaaaaaa{r:05x}"))
            .join("events.jsonl");
        if p.exists() {
            let sc = diag_store::scan_stream_file(&p);
            total_events += sc.lines.len() as u64;
            total_bytes += sc.bytes;
        }
    }
    assert!(
        total_events <= GLOBAL_MAX_EVENTS,
        "total_events={total_events}"
    );
    assert!(total_bytes <= GLOBAL_MAX_BYTES, "total_bytes={total_bytes}");
}

#[test]
fn collector_submissions_maps_all_17_branches_and_flushes_outside_lock() {
    let tmp = TempDir::new("collector-17");
    let run = "019352e4-1234-789a-bcde-c011ec700001";
    let common = tmp.path();
    let run_root = common.join("agent-flow").join("runs").join(run);
    let ws = common.join("ws");
    fs::create_dir_all(&run_root).unwrap();
    fs::create_dir_all(ws.join(".agent-flow-scratch")).unwrap();

    let sid = "sess-collector-ok";
    let sha_good = "a".repeat(64);
    let mut ledger = VecLedger::new(
        run,
        &[
            rec(
                run,
                "node.entered",
                json!({"invocation": "inv-1", "path": "execute/t1", "kind": "work", "scope": "task", "cause": "start", "inputs": {}}),
                Some("t1"),
                Some(1),
            ),
            rec(
                run,
                "render.emitted",
                json!({
                    "invocation": "inv-1",
                    "attempt": 1,
                    "role": "worker",
                    "render_digest": sha_good,
                    "prefix_digest": sha_good,
                    "suffix_digest": sha_good,
                    "prefix_bytes": 10,
                    "suffix_bytes": 0,
                    "est_tokens": 5,
                    "placement": "stdout_path",
                    "delivery": "offered",
                    "channel": "stdout_path",
                    "render_ref": {"path": "runs/r/render/1.md", "sha256": sha_good},
                    "prompt_ref": {"ref": "prompts/w.md", "sha256": sha_good},
                    "skills": [],
                    "budget": {"per_node_max": 100, "used": 10, "over": false},
                    "truncated": [],
                    "kit_version": crate::VERSION
                }),
                Some("t1"),
                Some(1),
            ),
            rec(
                run,
                "session.generation",
                json!({"session_id": sid, "generation": 1, "cause": "compact", "source": "hook", "line": 0}),
                None,
                None,
            ),
            rec(
                run,
                "session.compacting",
                json!({"session_id": sid, "trigger": "auto", "line": 0}),
                None,
                None,
            ),
            rec(
                run,
                "render.submitted",
                json!({"invocation": "inv-1", "attempt": 1, "channel": "continue_context", "bytes": 12, "sha256": sha_good, "generation": 1, "scope": "full", "line": 1}),
                Some("t1"),
                Some(1),
            ),
        ],
    );

    let mut obs = Map::new();
    let mut drafts = Vec::new();
    crate::interp::collect_with_diag(
        &mut ledger,
        &run_root,
        Some(&ws),
        &mut obs,
        Some(&mut drafts),
    )
    .unwrap();
    assert_eq!(drafts.len(), 1);
    assert_eq!(
        drafts[0].verdict_category,
        VerdictCategory::CollectionSkipped
    );
    assert_eq!(drafts[0].reason_code, ReasonCode::SpoolReadFailed);

    let b = Binding {
        schema: binding::SCHEMA,
        host: "claude".into(),
        session_id: sid.into(),
        run: run.into(),
        ws: "int-1".into(),
        checkout: ws.to_string_lossy().into_owned(),
        registration: repo::Registration {
            entry: "/g".into(),
            dev: 1,
            ino: 1,
            btime_ns: None,
        },
        attempt: 1,
        nonce_digest: "d".into(),
        seq: 1,
        bound_at: "t".into(),
        leader_snapshot: empty_snapshot(),
        transcript_path: None,
    };
    let mut b_bytes = serde_json::to_vec(&b).unwrap();
    b_bytes.push(b'\n');
    fs::write(run_root.join(binding::LOG), b_bytes).unwrap();

    let lines = [
        "{}".to_owned(),
        String::new(),
        "{not-json".to_owned(),
        json!({"schema": 2}).to_string(),
        json!({"schema": 1, "event": "other", "channel": "other"}).to_string(),
        json!({"schema": 1, "event": "pre_compact", "trigger": "manual", "session_id": "unbound"}).to_string(),
        json!({"schema": 1, "event": "pre_compact", "trigger": "bad", "session_id": sid}).to_string(),
        json!({"schema": 1, "event": "pre_compact", "trigger": "manual", "session_id": sid}).to_string(),
        json!({"schema": 1, "event": "session_start", "channel": "session_render", "cause": "compact", "session_id": "unbound", "invocation": null, "attempt": null, "bytes": null, "sha256": null}).to_string(),
        json!({"schema": 1, "event": "session_start", "channel": "session_render", "cause": "bad", "session_id": sid, "invocation": null, "attempt": null, "bytes": null, "sha256": null}).to_string(),
        json!({"schema": 1, "event": "session_start", "channel": "session_render", "cause": "resume", "session_id": sid, "invocation": null, "attempt": null, "bytes": null, "sha256": null}).to_string(),
        json!({"schema": 1, "event": "session_start", "channel": "session_render", "cause": "resume", "session_id": sid, "invocation": "inv-1"}).to_string(),
        json!({"schema": 1, "event": "bind", "channel": "continue_context", "session_id": sid, "invocation": "inv-1", "attempt": 1, "bytes": 10, "sha256": "short"}).to_string(),
        json!({"schema": 1, "event": "bind", "channel": "continue_context", "session_id": sid, "invocation": "inv-none", "attempt": 1, "bytes": 10, "sha256": sha_good}).to_string(),
        json!({"schema": 1, "event": "bind", "channel": "continue_context", "session_id": sid, "invocation": "inv-1", "attempt": 1, "bytes": 10, "sha256": sha_good, "scope": "bogus"}).to_string(),
        json!({"schema": 1, "event": "bind", "channel": "continue_context", "session_id": sid, "invocation": "inv-1", "attempt": 1, "bytes": 10, "sha256": sha_good}).to_string(),
    ];
    fs::write(
        ws.join(".agent-flow-scratch").join("renders.jsonl"),
        format!("{}\n", lines.join("\n")),
    )
    .unwrap();

    drafts.clear();
    crate::interp::collect_with_diag(
        &mut ledger,
        &run_root,
        Some(&ws),
        &mut obs,
        Some(&mut drafts),
    )
    .unwrap();

    let reasons: Vec<ReasonCode> = drafts.iter().map(|d| d.reason_code).collect();
    for expected in [
        ReasonCode::CommonPreWatermarkSkipped,
        ReasonCode::EmptyLineSkipped,
        ReasonCode::JsonParseError,
        ReasonCode::SchemaMismatch,
        ReasonCode::UnsupportedEventOrChannelSkipped,
        ReasonCode::CompactingUnboundOrSecret,
        ReasonCode::InvalidCompactTrigger,
        ReasonCode::CollectedToLedger,
        ReasonCode::GenerationUnboundOrSecret,
        ReasonCode::InvalidGenerationCause,
        ReasonCode::GenerationOnlyNoRender,
        ReasonCode::MalformedSubmission,
        ReasonCode::InvalidSha256,
        ReasonCode::NoMatchingRenderEmitted,
        ReasonCode::InvalidSubmitScope,
    ] {
        assert!(
            reasons.contains(&expected),
            "missing {expected:?} in {reasons:?}"
        );
    }

    ledger.fail_on_kind = Some("render.submitted");
    let mut err_drafts: Vec<CollectorDraft> = Vec::new();
    let mut err_obs = Map::new();
    let err_spool = json!({"schema": 1, "event": "bind", "channel": "continue_context", "session_id": sid, "invocation": "inv-1", "attempt": 1, "bytes": 10, "sha256": sha_good}).to_string();
    let padded = format!("{}\n{err_spool}\n", "\n".repeat(16));
    fs::write(ws.join(".agent-flow-scratch").join("renders.jsonl"), padded).unwrap();
    let push_res = crate::interp::collect_with_diag(
        &mut ledger,
        &run_root,
        Some(&ws),
        &mut err_obs,
        Some(&mut err_drafts),
    );
    assert!(push_res.is_err());
    assert_eq!(
        err_drafts.last().unwrap().reason_code,
        ReasonCode::LedgerAppendFailed
    );

    diag::emit_collector_events(common, None, drafts, 100);
    let stored = diag::read_stream(common, Some(run));
    for ev in &stored.events {
        assert!(
            ev["parent_seq"].is_null(),
            "collector must never forge parent_seq: {ev}"
        );
    }
}

fn parallel_fanout_base(run: &str) -> Vec<Map<String, Value>> {
    let digest = af_core::graph::expand(&af_core::graph::parallel_stage1()).digest();
    let item =
        |id: &str| json!({"spec_id": id, "requirement": "r", "verifier": {"kind": "manual"}});
    let mut list = vec![
        rec(
            run,
            "policy.pinned",
            json!({
                "max_attempts": 2, "max_plan_revs": 2, "review_rounds_max": 2, "max_plan_submissions": 5,
                "max_revisions": 3, "max_revision_acks": 2, "max_node_invocations": null,
                "provider_retry": {"max": 3, "backoff_s": [1]}, "verify": {"rerun_on_fail": 0},
                "changed_paths_max": 10, "max_parallel": 2
            }),
            None,
            None,
        ),
        rec(
            run,
            "bundle.pinned",
            json!({
                "graph": {
                    "id": "parallel", "version": 1, "digest_source": "d", "digest_expanded": digest,
                    "treatment_digest": "d", "subgraphs": {}, "node_types": {}, "prompts": {},
                    "loader_format": "1", "source": null, "eval_status": "candidate", "selected_by": "explicit"
                },
                "team": null, "skills": {}, "skills_placements": {},
                "profile": {
                    "stacks": [{
                        "id": "default", "profile": "p", "digest": "d", "root": ".",
                        "provision_root": ".", "depends_on": [], "gates_always": false,
                        "selected_by": "explicit", "overrides_team": false,
                        "ignored_overrides": [], "signals": []
                    }],
                    "policy": {"verify": {"stacks": "all"}, "require_gates": "warn"},
                    "detect_rules_digest": "d", "stacks_declaration_digest": "d", "effective_digest": "d"
                }
            }),
            None,
            None,
        ),
        rec(
            run,
            "ws.allocated",
            json!({
                "ws": "int-1", "kind": "integration", "path": "/int", "branch": "refs/heads/int-1",
                "base_oid": "b0", "host_registrations": null
            }),
            None,
            None,
        ),
        rec(
            run,
            "node.entered",
            json!({"invocation": "i1", "path": "spec", "kind": "spec", "scope": "run", "cause": "start", "inputs": {}}),
            None,
            None,
        ),
        rec(
            run,
            "spec.baselined",
            json!({"rev": 1, "cause": "initial", "artifact_path": "s", "artifact_digest": "d", "items": [item("S1"), item("S2")]}),
            None,
            None,
        ),
        rec(
            run,
            "evidence.tree",
            json!({
                "sha": "s1", "clean": true, "diff": {"base_oid": "b0", "target_oid": "s1"},
                "changed_paths": [".agent-flow/spec.md"], "changed_paths_digest": "d",
                "changed_paths_truncated": false, "tree_hash": "Ts1"
            }),
            None,
            None,
        ),
    ];

    let drive_step = |l: &mut Vec<Map<String, Value>>| -> af_core::next::Next {
        for _ in 0..64 {
            let bytes = seal_list(run, l);
            let recs = af_core::read(&bytes, run).ledger.records;
            let step = af_core::next::fold(&recs).next_step();
            match step.effect.clone() {
                af_core::next::Effect::Edge {
                    edge, evidenced, ..
                } => {
                    if let Some((sha, attempt)) = evidenced {
                        l.push(rec(
                            run,
                            "task.evidenced",
                            json!({"sha": sha}),
                            edge.task.as_deref(),
                            Some(attempt),
                        ));
                    }
                    if edge.key == "joined" {
                        l.push(rec(run, "fan_out.joined", json!({}), None, None));
                    }
                    let p = af_core::next::edge_payload(&edge, "x");
                    l.push(rec(run, "edge.taken", p, edge.task.as_deref(), None));
                }
                af_core::next::Effect::Enter {
                    task,
                    invocation,
                    path,
                    kind,
                    cause,
                    inputs,
                } => {
                    l.push(rec(
                        run,
                        "node.entered",
                        json!({"invocation": invocation, "path": path, "kind": kind, "scope": "task", "task": task, "cause": cause, "inputs": inputs}),
                        Some(&task),
                        None,
                    ));
                }
                af_core::next::Effect::Reserve {
                    task,
                    attempt,
                    cause,
                    ..
                } => {
                    l.push(rec(
                        run,
                        "attempt.reserved",
                        json!({"task": task, "attempt": attempt, "nonce": format!("n-{task}-{attempt}"), "cause": cause}),
                        Some(&task),
                        Some(attempt),
                    ));
                }
                _ => return step,
            }
        }
        panic!("drive_step did not stabilize")
    };

    assert_eq!(drive_step(&mut list).decision, Decision::Render);
    list.push(rec(
        run,
        "plan.validated",
        json!({"rev": 1, "cause": "initial", "spec_rev": 1, "tasks": [{"task_id": "t1", "def_digest": "d1"}, {"task_id": "t2", "def_digest": "d2"}]}),
        None,
        None,
    ));
    assert_eq!(drive_step(&mut list).decision, Decision::Spawn);

    let latest_node_inv = |recs: &[Record], task: &str| -> String {
        recs.iter()
            .rev()
            .find_map(|r| match &r.payload {
                Payload::NodeEntered(e) if e.task.as_deref() == Some(task) => {
                    Some(e.invocation.clone())
                }
                _ => None,
            })
            .unwrap()
    };
    let recs_spawn = af_core::read(&seal_list(run, &list), run).ledger.records;
    let inv_t1 = latest_node_inv(&recs_spawn, "t1");
    list.push(rec(
        run,
        "managed.allocated",
        json!({"generation": 1, "invocation": inv_t1, "attempt": 1, "path": "/g", "base_oid": "b0", "task_ref": "refs/heads/af/r/t1-a1/head", "expected_integration": "b0", "manifest_digest": "m"}),
        Some("t1"),
        Some(1),
    ));
    list.push(rec(
        run,
        "managed.stopped",
        json!({"generation": 1, "invocation": inv_t1, "attempt": 1, "quiescent": true, "exit_code": 0, "signal": null, "interrupted": false, "timed_out": false, "escaped": false, "output_truncated": false, "spawn_errno": null}),
        Some("t1"),
        Some(1),
    ));
    list.push(rec(
        run,
        "task.published",
        json!({"generation": 1, "invocation": inv_t1, "attempt": 1, "candidate": "c1", "tree_hash": "Tc1", "base_oid": "b0", "task_ref": "refs/heads/af/r/t1-a1/head", "changed_paths": ["src/a"], "changed_paths_digest": "d", "changed_paths_truncated": false}),
        Some("t1"),
        Some(1),
    ));
    list.push(rec(
        run,
        "evidence.verify",
        json!({"sha": "c1", "tree_hash": "Tc1", "result": "green", "stack_id": "default", "flaky": false}),
        Some("t1"),
        Some(1),
    ));
    let _ = drive_step(&mut list);

    let recs_mid = af_core::read(&seal_list(run, &list), run).ledger.records;
    let inv_t2 = recs_mid
        .iter()
        .rev()
        .find_map(|r| match &r.payload {
            Payload::NodeEntered(e) if e.task.as_deref() == Some("t2") => {
                Some(e.invocation.clone())
            }
            _ => None,
        })
        .unwrap();
    list.push(rec(
        run,
        "managed.allocated",
        json!({"generation": 1, "invocation": inv_t2, "attempt": 1, "path": "/g2", "base_oid": "b0", "task_ref": "refs/heads/af/r/t2-a1/head", "expected_integration": "b0", "manifest_digest": "m"}),
        Some("t2"),
        Some(1),
    ));
    list
}

#[test]
fn fixture_148_stalled_recovery_contrast_and_103_env_unavailable() {
    let tmp = TempDir::new("148-contrast");
    let common = tmp.path();

    let run_a = "019352e4-1234-789a-bcde-00000000148a";
    let mut list_a = parallel_fanout_base(run_a);
    let recs_a0 = af_core::read(&seal_list(run_a, &list_a), run_a)
        .ledger
        .records;
    let inv_t2_a = recs_a0
        .iter()
        .rev()
        .find_map(|r| match &r.payload {
            Payload::NodeEntered(e) if e.task.as_deref() == Some("t2") => {
                Some(e.invocation.clone())
            }
            _ => None,
        })
        .unwrap();
    list_a.push(rec(
        run_a,
        "managed.stopped",
        json!({"generation": 1, "invocation": inv_t2_a, "attempt": 1, "quiescent": true, "exit_code": 0, "signal": null, "interrupted": false, "timed_out": false, "escaped": false, "output_truncated": false, "spawn_errno": null}),
        Some("t2"),
        Some(1),
    ));
    let bytes_a_pre = seal_list(run_a, &list_a);
    let read_a_pre = af_core::read(&bytes_a_pre, run_a);
    assert_eq!(
        af_core::decide_read(&read_a_pre),
        Decision::Blocked(Blocked::UnknownUnresolved)
    );
    let (rc_class_a, rc_exits_a) = af_core::recovery::of_decision(
        &read_a_pre.ledger.records,
        &Decision::Blocked(Blocked::UnknownUnresolved),
    )
    .unwrap();
    assert_eq!(rc_class_a, af_core::recovery::Class::ResumeClosed);
    assert_eq!(rc_exits_a, vec![af_core::recovery::Exit::Continue]);

    let diag_a =
        diag_state::diagnose_run_state(common, run_a, Some(&bytes_a_pre), None, None, false);
    assert_eq!(
        diag_a.recovery_classification,
        RecoveryClassification::NormalRecovery
    );
    assert_eq!(diag_a.expected_contract, "receipt_matched");

    list_a.push(rec(
        run_a,
        "task.published",
        json!({"generation": 1, "invocation": inv_t2_a, "attempt": 1, "candidate": "c2", "tree_hash": "Tc2", "base_oid": "b0", "task_ref": "refs/heads/af/r/t2-a1/head", "changed_paths": ["src/b"], "changed_paths_digest": "d", "changed_paths_truncated": false}),
        Some("t2"),
        Some(1),
    ));
    list_a.push(rec(
        run_a,
        "evidence.verify",
        json!({"sha": "c2", "tree_hash": "Tc2", "result": "green", "stack_id": "default", "flaky": false}),
        Some("t2"),
        Some(1),
    ));
    let mut step_a = af_core::next::fold(
        &af_core::read(&seal_list(run_a, &list_a), run_a)
            .ledger
            .records,
    )
    .next_step();
    for _ in 0..8 {
        match step_a.effect.clone() {
            af_core::next::Effect::Edge {
                edge, evidenced, ..
            } => {
                if let Some((sha, attempt)) = evidenced {
                    list_a.push(rec(
                        run_a,
                        "task.evidenced",
                        json!({"sha": sha}),
                        edge.task.as_deref(),
                        Some(attempt),
                    ));
                }
                if edge.key == "joined" {
                    list_a.push(rec(run_a, "fan_out.joined", json!({}), None, None));
                }
                let p = af_core::next::edge_payload(&edge, "x");
                list_a.push(rec(run_a, "edge.taken", p, edge.task.as_deref(), None));
            }
            _ => break,
        }
        step_a = af_core::next::fold(
            &af_core::read(&seal_list(run_a, &list_a), run_a)
                .ledger
                .records,
        )
        .next_step();
    }
    assert!(
        matches!(step_a.decision, Decision::Merge),
        "got {:?}",
        step_a.decision
    );

    for (idx, (flag_json, expected_reason)) in [
        (json!({"interrupted": true, "escaped": false, "output_truncated": false, "spawn_errno": null}), "receipt_interrupted"),
        (json!({"interrupted": false, "escaped": true, "output_truncated": false, "spawn_errno": null}), "receipt_escaped"),
        (json!({"interrupted": false, "escaped": false, "output_truncated": true, "spawn_errno": null}), "receipt_output_truncated"),
        (json!({"interrupted": false, "escaped": false, "output_truncated": false, "spawn_errno": 2}), "receipt_spawn_errno"),
    ].into_iter().enumerate() {
        let run_b = format!("019352e4-1234-789a-bcde-0000000148b{idx}");
        let mut list_b = parallel_fanout_base(&run_b);
        let recs_b0 = af_core::read(&seal_list(&run_b, &list_b), &run_b).ledger.records;
        let inv_t2_b = recs_b0
            .iter()
            .rev()
            .find_map(|r| match &r.payload {
                Payload::NodeEntered(e) if e.task.as_deref() == Some("t2") => Some(e.invocation.clone()),
                _ => None,
            })
            .unwrap();
        list_b.push(rec(
            &run_b,
            "managed.stopped",
            json!({
                "generation": 1, "invocation": inv_t2_b, "attempt": 1, "quiescent": true,
                "exit_code": 0, "signal": null,
                "interrupted": flag_json["interrupted"],
                "timed_out": false,
                "escaped": flag_json["escaped"],
                "output_truncated": flag_json["output_truncated"],
                "spawn_errno": flag_json["spawn_errno"]
            }),
            Some("t2"),
            Some(1),
        ));
        let bytes_b = seal_list(&run_b, &list_b);
        let read_b = af_core::read(&bytes_b, &run_b);
        assert_eq!(af_core::decide_read(&read_b), Decision::Blocked(Blocked::UnknownUnresolved));
        let (cls_b, exits_b) = af_core::recovery::of_decision(&read_b.ledger.records, &Decision::Blocked(Blocked::UnknownUnresolved)).unwrap();
        assert_eq!(cls_b, af_core::recovery::Class::ResumeClosed);
        assert_eq!(exits_b, vec![af_core::recovery::Exit::Continue]);
        let diag_b = diag_state::diagnose_run_state(common, &run_b, Some(&bytes_b), None, None, false);
        assert_eq!(diag_b.recovery_classification, RecoveryClassification::StalledRecovery);
        assert_eq!(diag_b.actual_reason, expected_reason);
        assert_eq!(diag_b.expected_contract, "receipt_matched");
    }

    let run_103 = "019352e4-1234-789a-bcde-000000000103";
    let mut list_103 = vec![];
    list_103.push(rec(
        run_103,
        "evidence.verify",
        json!({"sha": "c1", "tree_hash": "Tc1", "result": "fail", "stack_id": "default", "flaky": false}),
        Some("t1"),
        Some(1),
    ));
    let bytes_103 = seal_list(run_103, &list_103);
    let diag_103 = diag_state::diagnose_run_state(
        common,
        run_103,
        Some(&bytes_103),
        Some(&Decision::Blocked(Blocked::GateUnavailable)),
        None,
        true,
    );
    assert_eq!(diag_103.recorded_verify_status.as_deref(), Some("fail"));
    assert_eq!(diag_103.confirmed_root_cause, RootCause::EnvUnavailable);
    assert_eq!(
        diag_103.diagnostic_classification,
        diag_state::DiagnosticClassification::EnvUnavailable
    );
    assert_eq!(diag_103.actual_reason, "gate_unavailable");
}

#[test]
fn host_absence_classification_and_spool_separation_including_red_control() {
    assert_eq!(
        diag_state::classify_host_absence(true, Some(false), false, false),
        HostAbsenceVerdict::ConfirmedHookNotInvoked
    );
    assert_eq!(
        diag_state::classify_host_absence(true, None, false, false),
        HostAbsenceVerdict::NoConclusion
    );
    assert_eq!(
        diag_state::classify_host_absence(true, None, true, false),
        HostAbsenceVerdict::HookSpawnFailed
    );
    assert_eq!(
        diag_state::classify_host_absence(false, None, false, false),
        HostAbsenceVerdict::HostUnobserved
    );

    let tmp = TempDir::new("spool-sep");
    let ws = tmp.path().join("ws");
    fs::create_dir_all(ws.join(".agent-flow-scratch")).unwrap();
    let renders = ws.join(".agent-flow-scratch").join("renders.jsonl");
    fs::write(
        &renders,
        "{\"schema\":1,\"event\":\"bind\",\"channel\":\"continue_context\"}\n",
    )
    .unwrap();

    let verify_pure_renders = |path: &Path| -> Result<(), &'static str> {
        let content = fs::read_to_string(path).map_err(|_| "read_err")?;
        for line in content.lines().filter(|l| !l.trim().is_empty()) {
            let v: Value = serde_json::from_str(line).map_err(|_| "json_err")?;
            if v.get("verdict_category").is_some()
                || v.get("reason_code").is_some()
                || v.get("event_seq").is_some()
            {
                return Err("diagnostic_leak_in_renders_jsonl");
            }
        }
        Ok(())
    };
    assert!(verify_pure_renders(&renders).is_ok());

    OpenOptions::new()
        .append(true)
        .open(&renders)
        .unwrap()
        .write_all(
            b"{\"schema\":1,\"verdict_category\":\"observed\",\"reason_code\":\"render_handed\"}\n",
        )
        .unwrap();
    assert_eq!(
        verify_pure_renders(&renders),
        Err("diagnostic_leak_in_renders_jsonl")
    );
}

#[test]
fn hook_world_unbound_total_order_and_spool_error_classification() {
    let tmp = TempDir::new("unbound-order");
    let leader = tmp.path().join("leader");
    let common = tmp.path().join("common");
    let bin = tmp.path().join("kit/bin/af");
    fs::create_dir_all(&leader).unwrap();
    fs::create_dir_all(bin.parent().unwrap()).unwrap();
    fs::write(&bin, b"dummy").unwrap();
    fs::write(
        tmp.path().join("kit/kit.json"),
        json!({
            "schema": 2,
            "generation": 1,
            "kit": {
                "version": crate::VERSION,
                "target": "x86_64-unknown-linux-gnu",
                "artifact_digest": sha256_hex(b"dummy")
            },
            "root": {"leader": leader, "common_dir": common},
            "binary": {"path": bin, "sha256": sha256_hex(b"dummy")},
            "hooks": {"hosts": ["claude"]},
            "managed_hooks": {},
            "host_registrations": {}
        })
        .to_string(),
    )
    .unwrap();
    let kit = KitRecord::parse(&fs::read(tmp.path().join("kit/kit.json")).unwrap()).unwrap();

    let run1 = "019352e4-1234-789a-bcde-000000000u01";
    let run2 = "019352e4-1234-789a-bcde-000000000u02";
    let rdir1 = common.join("agent-flow/runs").join(run1);
    let rdir2 = common.join("agent-flow/runs").join(run2);
    fs::create_dir_all(&rdir1).unwrap();
    fs::create_dir_all(&rdir2).unwrap();
    let bytes1 = seal_list(
        run1,
        &[rec(
            run1,
            "run.aborted",
            json!({
                "authorized_by": {"kind": "human", "channel": "chat", "session_id": null, "turn_ref": null},
                "recorded_by": {"kind": "controller"},
                "cause": "user",
                "via": "command"
            }),
            None,
            None,
        )],
    );
    fs::write(rdir1.join("ledger.jsonl"), &bytes1).unwrap();
    fs::write(rdir2.join("ledger.jsonl"), b"{broken\n").unwrap();

    let sid = "sess-order";
    let mk_b = |run: &str, attempt: u64, seq: u64| Binding {
        schema: binding::SCHEMA,
        host: "claude".into(),
        session_id: sid.into(),
        run: run.into(),
        ws: "int-1".into(),
        checkout: tmp.path().join("ws").to_string_lossy().into_owned(),
        registration: repo::Registration {
            entry: "/g".into(),
            dev: 1,
            ino: 1,
            btime_ns: None,
        },
        attempt,
        nonce_digest: "d".into(),
        seq,
        bound_at: "t".into(),
        leader_snapshot: empty_snapshot(),
        transcript_path: None,
    };

    let b1 = serde_json::to_string(&mk_b(run1, 1, 1)).unwrap();
    fs::write(rdir1.join(binding::LOG), format!("{{corrupt-line\n{b1}\n")).unwrap();
    fs::write(rdir2.join(binding::LOG), "{only-corrupt\n").unwrap();

    let ev = HostEvent {
        schema: 1,
        host: "claude".into(),
        host_version: None,
        event: EventKind::PostTool,
        tool: Tool {
            class: ToolClass::Command,
            name_raw: Some("Bash".into()),
        },
        tool_use_id: None,
        command: Some("ls".into()),
        cwd: None,
        paths: Vec::new(),
        exit_code: Some(0),
        exit_source: ExitSource::Payload,
        host_reported_success: Some(true),
        output_lines: Vec::new(),
        session_id: Some(sid.into()),
        agent_id: None,
        permission_mode: None,
        transcript_path: None,
        session_source: None,
        compact_trigger: None,
        attribution: None,
        unrecognized_payload: None,
        raw_digest: "d".into(),
    };

    let world = crate::hook::World::load(kit.clone()).unwrap();
    let spec = world.diagnose_unbound(Host::Claude, &ev);
    assert_eq!(spec.verdict_category, Some(VerdictCategory::NormalExcluded));
    assert_eq!(spec.reason_code, Some(ReasonCode::UnboundClaimLost));
    assert_eq!(world.binding_corrupt_count_for_test(), 2);

    fs::remove_file(rdir1.join(binding::LOG)).unwrap();
    let mut b_corrupt = mk_b(run2, 2, 1);
    b_corrupt.run = run2.into();
    fs::write(
        rdir2.join(binding::LOG),
        format!("{}\n", serde_json::to_string(&b_corrupt).unwrap()),
    )
    .unwrap();
    let world_corrupt = crate::hook::World::load(kit.clone()).unwrap();
    let spec_corrupt = world_corrupt.diagnose_unbound(Host::Claude, &ev);
    assert_eq!(
        spec_corrupt.verdict_category,
        Some(VerdictCategory::HookError)
    );
    assert_eq!(
        spec_corrupt.reason_code,
        Some(ReasonCode::TargetRunLedgerCorrupted)
    );

    fs::remove_file(rdir2.join(binding::LOG)).unwrap();
    let dir_log = rdir2.join(binding::LOG);
    fs::create_dir_all(&dir_log).unwrap();
    let world_io = crate::hook::World::load(kit.clone()).unwrap();
    let spec_io = world_io.diagnose_unbound(Host::Claude, &ev);
    assert_eq!(spec_io.verdict_category, Some(VerdictCategory::HookError));
    assert_eq!(spec_io.reason_code, Some(ReasonCode::BindLogReadFailed));
    let _ = fs::Permissions::from_mode(0o755);
}

#[test]
fn fixture_stale_ledger_read_preserves_world_snapshot_seq_under_concurrent_append() {
    let tmp = TempDir::new("stale-snap");
    let leader = tmp.path().join("leader");
    let common = leader.join(".git");
    let ws = tmp.path().join("ws-stale");
    fs::create_dir_all(&leader).unwrap();
    let run_git = |cwd: &Path, args: &[&str]| {
        let out = std::process::Command::new("git")
            .args(args)
            .current_dir(cwd)
            .output()
            .unwrap();
        assert!(out.status.success(), "{:?}", out);
    };
    run_git(&leader, &["init", "-q", "-b", "main"]);
    run_git(&leader, &["config", "user.name", "t"]);
    run_git(&leader, &["config", "user.email", "t@e"]);
    fs::write(leader.join("README.md"), "base\n").unwrap();
    run_git(&leader, &["add", "README.md"]);
    run_git(&leader, &["commit", "-q", "-m", "init"]);
    run_git(
        &leader,
        &["worktree", "add", "-q", "-b", "int-1", ws.to_str().unwrap()],
    );

    fs::create_dir_all(tmp.path().join("kit")).unwrap();
    let bin = std::env::current_exe().unwrap();
    let d_hex = sha256_hex(b"dummy");
    let kit_bytes = json!({
        "schema": 2,
        "generation": 1,
        "kit": {"version": crate::VERSION, "target": "t", "artifact_digest": d_hex},
        "root": {"leader": leader.to_string_lossy(), "common_dir": common.to_string_lossy()},
        "binary": {"path": bin, "sha256": d_hex},
        "hooks": {"hosts": ["claude"]},
        "managed_hooks": {},
        "host_registrations": {}
    });
    fs::write(
        tmp.path().join("kit/kit.json"),
        serde_json::to_vec(&kit_bytes).unwrap(),
    )
    .unwrap();
    let kit = KitRecord::parse(&fs::read(tmp.path().join("kit/kit.json")).unwrap()).unwrap();

    let run = "019352e4-1234-789a-bcde-0000000057a1";
    let rdir = common.join("agent-flow/runs").join(run);
    fs::create_dir_all(&rdir).unwrap();
    fs::create_dir_all(leader.join(".agent-flow/runs").join(run)).unwrap();
    fs::write(
        leader.join(".agent-flow/runs").join(run).join("active"),
        format!("{{\"run\":\"{run}\",\"ws\":\"int-1\"}}\n"),
    )
    .unwrap();
    let tok = "tok-stale-secret";
    fs::write(rdir.join("secret"), tok).unwrap();

    let mut recs = parallel_fanout_base(run);
    let last_attempt_idx = recs
        .iter()
        .rposition(|r| r.get("type").and_then(Value::as_str) == Some("attempt.reserved"))
        .unwrap();
    let target_attempt = recs[last_attempt_idx]["attempt"].as_u64().unwrap();
    recs[last_attempt_idx]["payload"]["nonce"] = json!(tok);
    for r in &mut recs {
        if r.get("type").and_then(Value::as_str) == Some("ws.allocated") {
            r["payload"]["ws"] = json!("int-1");
            r["payload"]["path"] = json!(ws.to_string_lossy());
            r["payload"]["branch"] = json!("refs/heads/int-1");
        }
    }

    let initial_bytes = seal_list(run, &recs);
    let initial_parsed = af_core::read(&initial_bytes, run);
    assert!(initial_parsed.error.is_none(), "{:?}", initial_parsed.error);
    let initial_last = initial_parsed.ledger.records.last().unwrap().clone();
    fs::write(rdir.join("ledger.jsonl"), &initial_bytes).unwrap();

    let reg = af_boundary::repo::registration(&common, &ws).unwrap();
    let sid = "sess-stale-snap";
    let b = Binding {
        schema: binding::SCHEMA,
        host: "claude".into(),
        session_id: sid.into(),
        run: run.into(),
        ws: "int-1".into(),
        checkout: ws.to_string_lossy().into_owned(),
        registration: reg,
        attempt: target_attempt,
        nonce_digest: sha256_hex(tok.as_bytes()),
        seq: 1,
        bound_at: "t".into(),
        leader_snapshot: empty_snapshot(),
        transcript_path: None,
    };
    let mut b_line = serde_json::to_vec(&b).unwrap();
    b_line.push(b'\n');
    fs::write(rdir.join(binding::LOG), b_line).unwrap();

    let world = crate::hook::World::load(kit).unwrap();

    let next_rec = rec(
        run,
        "session.compacting",
        json!({"session_id": sid, "trigger": "auto", "line": 0}),
        None,
        None,
    );
    let appended_line = seal_next(&initial_bytes, run, next_rec).unwrap();
    let mut advanced_bytes = initial_bytes;
    advanced_bytes.extend_from_slice(&appended_line);
    let advanced_parsed = af_core::read(&advanced_bytes, run);
    assert!(advanced_parsed.error.is_none());
    let advanced_last = advanced_parsed.ledger.records.last().unwrap();
    assert_eq!(advanced_last.seq, initial_last.seq + 1);
    fs::write(rdir.join("ledger.jsonl"), &advanced_bytes).unwrap();

    let ev = HostEvent {
        schema: 1,
        host: "claude".into(),
        host_version: None,
        event: EventKind::PostTool,
        tool: Tool {
            class: ToolClass::Command,
            name_raw: Some("Bash".into()),
        },
        tool_use_id: None,
        command: Some("ls".into()),
        cwd: Some(ws.to_string_lossy().into_owned()),
        paths: Vec::new(),
        exit_code: Some(0),
        exit_source: ExitSource::Payload,
        host_reported_success: Some(true),
        output_lines: Vec::new(),
        session_id: Some(sid.into()),
        agent_id: None,
        permission_mode: None,
        transcript_path: None,
        session_source: None,
        compact_trigger: None,
        attribution: None,
        unrecognized_payload: None,
        raw_digest: "d".into(),
    };
    let (_verdict, drafts) =
        crate::hook::pending_render_events_for_test(&world, Host::Claude, &ev, "pending-render");
    let snap = drafts
        .iter()
        .find_map(|d| d.ledger_snapshot.as_ref())
        .expect("ledger_snapshot recorded");
    assert_eq!(snap.seq, initial_last.seq);
    assert_eq!(snap.hash, initial_last.hash);
    assert_eq!(snap.read_source, ReadSource::WorldLoaded);
    assert_eq!(snap.consumed_by, Some(ConsumedBy::PendingRender));
    assert_ne!(snap.seq, advanced_last.seq);
}

#[test]
fn stream_path_traversal_symlink_and_internal_writer_validation_fail_closed() {
    for bad_stream in [
        "",
        "other",
        "runs/",
        "runs/.",
        "runs/..",
        "runs/../../../evil",
        "runs//tmp/evil",
        "runs/nested/run",
        "runs/a\\b",
        "runs/bad\0id",
    ] {
        assert!(
            diag_store::stream_rel_path(bad_stream).is_err(),
            "expected rejection for {bad_stream:?}"
        );
    }

    let tmp = TempDir::new("traversal-check");
    let diag_dir = diag_store::diag_root(tmp.path());
    let mut ev = sample_draft(
        "runs/../../../evil",
        None,
        "pending-render",
        ReasonCode::HookJudged,
    )
    .to_v1_value();
    let bad_ctx = WriteBatchCtx {
        diag_dir: &diag_dir,
        stream: "runs/../../../evil",
        run_alias: None,
        hook_name_for_timeout: "pending-render",
        corr_key_for_timeout: "00000000-0000-4000-8000-000000000001",
        ts_now: "2026-11-22T00:00:00Z",
        is_hook_path: true,
    };
    let out =
        diag_store::write_hook_or_cli_batch(&bad_ctx, std::slice::from_mut(&mut ev), &diag::uuidv4);
    assert!(out.dropped_io);
    assert!(out.assigned_seqs.is_empty());
    assert!(!tmp.path().join("evil").exists());
    assert!(!diag_dir.exists());

    let bogus_common = TempDir::new("bogus-common");
    let valid_run = "019352e4-1234-789a-bcde-f0123456789a";
    let bogus_handoff = diag::WriterHandoff {
        common: bogus_common.path().to_path_buf(),
        events: vec![sample_draft(
            &format!("runs/{valid_run}"),
            Some(valid_run),
            "pending-render",
            ReasonCode::HookJudged,
        )],
    };
    diag::run_internal_writer(&serde_json::to_vec(&bogus_handoff).unwrap());
    assert!(!diag_store::diag_root(bogus_common.path()).exists());

    let git_common = TempDir::new("git-common");
    fs::write(git_common.path().join("HEAD"), "ref: refs/heads/main\n").unwrap();
    fs::create_dir_all(git_common.path().join("objects")).unwrap();

    let bad_handoffs = [
        diag::WriterHandoff {
            common: git_common.path().to_path_buf(),
            events: vec![sample_draft(
                "runs/not-a-uuidv7",
                Some("not-a-uuidv7"),
                "pending-render",
                ReasonCode::HookJudged,
            )],
        },
        diag::WriterHandoff {
            common: git_common.path().to_path_buf(),
            events: vec![sample_draft(
                UNASSOCIATED_STREAM,
                Some(valid_run),
                "pending-render",
                ReasonCode::HookJudged,
            )],
        },
        diag::WriterHandoff {
            common: git_common.path().to_path_buf(),
            events: vec![sample_draft(
                &format!("runs/{valid_run}"),
                Some(valid_run),
                "bad/hook",
                ReasonCode::HookJudged,
            )],
        },
    ];
    for bh in &bad_handoffs {
        diag::run_internal_writer(&serde_json::to_vec(bh).unwrap());
    }
    assert!(!diag_store::diag_root(git_common.path()).exists());

    let ok_handoff = diag::WriterHandoff {
        common: git_common.path().to_path_buf(),
        events: vec![sample_draft(
            &format!("runs/{valid_run}"),
            Some(valid_run),
            "pending-render",
            ReasonCode::HookJudged,
        )],
    };
    diag::run_internal_writer(&serde_json::to_vec(&ok_handoff).unwrap());
    let read_ok = diag::read_stream(git_common.path(), Some(valid_run));
    assert_eq!(read_ok.events.len(), 1);
}

#[test]
fn saturation_drop_preserves_next_seq_and_enforces_ceiling_without_hook_bypass() {
    fn setup_saturated_store(tmp: &TempDir, active_run: &str, active_events: u64) -> PathBuf {
        let diag_dir = diag_store::diag_root(tmp.path());
        fs::create_dir_all(&diag_dir).unwrap();
        let active_stream = format!("runs/{active_run}");
        let filler_total = GLOBAL_MAX_EVENTS - active_events + 50;
        let per_ended = 4000u64;
        let ended_count = filler_total / per_ended;
        let mut streams = OrderedStreams::default();
        let recent_ts = "2026-11-22T00:00:00Z";

        for e in 0..ended_count {
            let erun = format!("019352e4-1234-789a-bcde-e0000000{e:04x}");
            let rdir = tmp.path().join("agent-flow").join("runs").join(&erun);
            fs::create_dir_all(&rdir).unwrap();
            fs::write(rdir.join("aborted.json"), b"{}").unwrap();
            let sdir = diag_dir.join("runs").join(&erun);
            fs::create_dir_all(&sdir).unwrap();
            let count = if e + 1 == ended_count {
                filler_total - per_ended * e
            } else {
                per_ended
            };
            let mut buf = Vec::new();
            for seq in 1..=count {
                let mut ev = sample_draft(
                    &format!("runs/{erun}"),
                    Some(&erun),
                    "none",
                    ReasonCode::HookJudged,
                )
                .to_v1_value();
                ev["event_seq"] = json!(seq);
                ev["ts"] = json!(recent_ts);
                let mut line = serde_json::to_vec(&ev).unwrap();
                line.push(b'\n');
                buf.extend_from_slice(&line);
            }
            fs::write(sdir.join("events.jsonl"), buf).unwrap();
        }

        let adir = diag_dir.join("runs").join(active_run);
        fs::create_dir_all(&adir).unwrap();
        let mut abuf = Vec::new();
        for seq in 1..=active_events {
            let mut ev = sample_draft(
                &active_stream,
                Some(active_run),
                "pending-render",
                ReasonCode::HookJudged,
            )
            .to_v1_value();
            ev["event_seq"] = json!(seq);
            ev["ts"] = json!(recent_ts);
            let mut line = serde_json::to_vec(&ev).unwrap();
            line.push(b'\n');
            abuf.extend_from_slice(&line);
        }
        fs::write(adir.join("events.jsonl"), abuf).unwrap();
        streams.touch_or_insert(
            active_stream,
            StreamMeta {
                next_seq: active_events + 1,
                evicted_min_seq: 0,
                evicted_max_seq: 0,
                evicted_count: 0,
                reentry_floor_seq: None,
                prior_gap_unknown: false,
            },
        );
        let meta = Meta {
            global_seq_floor: 0,
            unsequenced_drops: 0,
            timeout_drops_unknown: false,
            total_bytes_cached: 1_000_000,
            total_events_cached: GLOBAL_MAX_EVENTS + 50,
            last_drain_id: None,
            streams,
            overflow_evicted_count: 0,
        };
        fs::write(
            diag_dir.join(".meta.json"),
            serde_json::to_vec(&meta).unwrap(),
        )
        .unwrap();
        diag_dir
    }

    let tmp_a = TempDir::new("sat-unrotated");
    let run_a = "019352e4-1234-789a-bcde-f000000000a1";
    let diag_a = setup_saturated_store(&tmp_a, run_a, 100);
    let stream_a = format!("runs/{run_a}");
    let out_a = write_single_event(&diag_a, &stream_a, Some(run_a), "2026-11-22T00:01:00Z");
    assert!(out_a.dropped_saturated);
    let meta_after_a: Meta =
        serde_json::from_slice(&fs::read(diag_a.join(".meta.json")).unwrap()).unwrap();
    assert_eq!(meta_after_a.unsequenced_drops, 1);
    assert_eq!(meta_after_a.streams.get(&stream_a).unwrap().next_seq, 101);

    let now_secs = crate::project::epoch_seconds("2026-11-23T00:00:00Z").unwrap();
    diag_store::evict_global_on_write_exit(
        tmp_a.path(),
        now_secs,
        "2026-11-22T00:02:00Z",
        &diag::uuidv4,
    );
    let next_a = write_single_event(&diag_a, &stream_a, Some(run_a), "2026-11-22T00:03:00Z");
    assert_eq!(next_a.assigned_seqs, vec![(stream_a.clone(), 101)]);
    let diag_res_a = diag_store::read_stream_diagnostics(tmp_a.path(), &stream_a);
    assert_eq!(diag_res_a.dropped_count, 1);
    assert_eq!(diag_res_a.lost_count, 0);
    assert!(!diag_res_a.events.iter().any(|e| {
        e["verdict_category"] == "record_lost" && e["reason_code"] == "io_write_failed"
    }));

    let tmp_b = TempDir::new("sat-cli-still-over");
    let run_b = "019352e4-1234-789a-bcde-f000000000b1";
    let diag_b = setup_saturated_store(&tmp_b, run_b, 155);
    let stream_b = format!("runs/{run_b}");
    let mut cli_ev = sample_draft(
        &stream_b,
        Some(run_b),
        "none",
        ReasonCode::StateTransitionDiagnosed,
    )
    .to_v1_value();
    cli_ev["ts"] = json!("2026-11-22T00:01:00Z");
    let cli_ctx = WriteBatchCtx {
        diag_dir: &diag_b,
        stream: &stream_b,
        run_alias: Some(run_b),
        hook_name_for_timeout: "none",
        corr_key_for_timeout: "00000000-0000-4000-8000-000000000002",
        ts_now: "2026-11-22T00:01:00Z",
        is_hook_path: false,
    };
    let out_b = diag_store::write_hook_or_cli_batch(
        &cli_ctx,
        std::slice::from_mut(&mut cli_ev),
        &diag::uuidv4,
    );
    assert!(out_b.dropped_saturated);
    let meta_after_b: Meta =
        serde_json::from_slice(&fs::read(diag_b.join(".meta.json")).unwrap()).unwrap();
    assert_eq!(meta_after_b.unsequenced_drops, 1);
    assert_eq!(meta_after_b.streams.get(&stream_b).unwrap().next_seq, 156);
}

#[test]
fn stage1_retention_removes_ended_lru_keeps_unfinished_floor_and_merges_unassoc_gap() {
    let tmp = TempDir::new("stage1-fixes");
    let diag_dir = diag_store::diag_root(tmp.path());
    let now_secs = crate::project::epoch_seconds("2026-11-23T00:00:00Z").unwrap();
    let old_ts = "2026-10-01T00:00:00Z";
    let recent_ts = "2026-11-22T00:00:00Z";

    let ended_run = "019352e4-1234-789a-bcde-eeeeeeee0011";
    let ended_rdir = tmp.path().join("agent-flow").join("runs").join(ended_run);
    fs::create_dir_all(&ended_rdir).unwrap();
    fs::write(ended_rdir.join("aborted.json"), b"{}").unwrap();
    write_single_event(
        &diag_dir,
        &format!("runs/{ended_run}"),
        Some(ended_run),
        old_ts,
    );

    let unfin_run = "019352e4-1234-789a-bcde-ffffffff0012";
    let unfin_stream = format!("runs/{unfin_run}");
    for _ in 0..3 {
        write_single_event(&diag_dir, &unfin_stream, Some(unfin_run), old_ts);
    }

    let prior_gap = json!({
        "schema": 1,
        "event_seq": 20,
        "verdict_category": "record_lost",
        "reason_code": "retention_evicted",
        "start_seq": 1,
        "end_seq": 20,
        "lost_count": 20,
        "ts": old_ts,
        "metrics": {"lost_count_unknown": true}
    });
    let mut u_buf = serde_json::to_vec(&prior_gap).unwrap();
    u_buf.push(b'\n');
    for seq in 21..=25u64 {
        let mut ev = sample_draft(
            UNASSOCIATED_STREAM,
            None,
            "pending-render",
            ReasonCode::HookJudged,
        )
        .to_v1_value();
        ev["event_seq"] = json!(seq);
        ev["ts"] = json!(old_ts);
        let mut s = serde_json::to_vec(&ev).unwrap();
        s.push(b'\n');
        u_buf.extend_from_slice(&s);
    }
    let mut fresh = sample_draft(
        UNASSOCIATED_STREAM,
        None,
        "pending-render",
        ReasonCode::HookJudged,
    )
    .to_v1_value();
    fresh["event_seq"] = json!(26);
    fresh["ts"] = json!(recent_ts);
    let mut fs_line = serde_json::to_vec(&fresh).unwrap();
    fs_line.push(b'\n');
    u_buf.extend_from_slice(&fs_line);
    fs::write(diag_dir.join("unassociated.jsonl"), u_buf).unwrap();

    diag_store::evict_global_on_write_exit(tmp.path(), now_secs, recent_ts, &diag::uuidv4);

    let meta_after: Meta =
        serde_json::from_slice(&fs::read(diag_dir.join(".meta.json")).unwrap()).unwrap();
    assert!(
        meta_after
            .streams
            .get(&format!("runs/{ended_run}"))
            .is_none()
    );
    assert!(!diag_dir.join("runs").join(ended_run).exists());

    let unfin_meta = meta_after.streams.get(&unfin_stream).unwrap();
    assert_eq!(unfin_meta.evicted_min_seq, 1);
    assert_eq!(unfin_meta.evicted_max_seq, 3);
    assert_eq!(unfin_meta.reentry_floor_seq, Some(4));

    let next_unfin = write_single_event(&diag_dir, &unfin_stream, Some(unfin_run), recent_ts);
    assert_eq!(next_unfin.assigned_seqs, vec![(unfin_stream.clone(), 4)]);

    let u_scan = diag_store::scan_stream_file(&diag_dir.join("unassociated.jsonl"));
    assert_eq!(u_scan.lines.len(), 2);
    let merged: Value = serde_json::from_slice(&u_scan.lines[0]).unwrap();
    assert_eq!(merged["verdict_category"], "record_lost");
    assert_eq!(merged["start_seq"], 1);
    assert_eq!(merged["end_seq"], 25);
    assert_eq!(merged["lost_count"], 25);
    assert_eq!(merged["metrics"]["lost_count_unknown"], true);
}
