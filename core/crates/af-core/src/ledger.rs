//! Ledger bytes → validated records (design §5, INV-6).
//!
//! A ledger is UTF-8 JSON lines, each the canonical JSON of one record
//! (object keys sorted bytewise, no insignificant whitespace, LF). `seq`
//! starts at 1 and is contiguous; `prev_hash` of the first record is
//! [`GENESIS`]; `hash` is the lowercase hex sha256 of the canonical JSON of
//! the record without its `hash` key. The first record is `run.created` and
//! every record names the same run.
//!
//! Reading never normalises damage: the result is the valid prefix plus the
//! first error, and callers turn that error into `blocked(ledger_corrupt)` or
//! `blocked(schema_ahead)` — never into an empty run.

use alloc::collections::BTreeSet;
use alloc::string::{String, ToString};
use alloc::vec::Vec;
use serde_json::{Map, Value};
use sha2::{Digest, Sha256};

use crate::record::{
    Actor, CostCallError, Envelope, Payload, SCHEMA, Seq, parse_cost_call, parse_payload,
};

/// `prev_hash` of the first record.
pub const GENESIS: &str = "0000000000000000000000000000000000000000000000000000000000000000";

/// One validated record.
#[derive(Debug, PartialEq)]
pub struct Record {
    pub seq: Seq,
    pub ts: String,
    pub kind: String,
    pub task: Option<String>,
    pub attempt: Option<u64>,
    pub actor: Actor,
    pub payload: Payload,
    pub hash: String,
}

impl Clone for Record {
    #[inline(never)]
    fn clone(&self) -> Self {
        Self {
            seq: self.seq,
            ts: self.ts.clone(),
            kind: self.kind.clone(),
            task: self.task.clone(),
            attempt: self.attempt,
            actor: self.actor.clone(),
            payload: self.payload.clone(),
            hash: self.hash.clone(),
        }
    }
}

/// The valid records of one run, in order.
#[derive(Clone, Debug, PartialEq, Default)]
pub struct Ledger {
    pub records: Vec<Record>,
}

impl Ledger {
    /// The hash a new record must name as `prev_hash`.
    pub fn tail_hash(&self) -> &str {
        self.records.last().map_or(GENESIS, |r| r.hash.as_str())
    }
}

/// Why reading stopped.
#[derive(Clone, Debug, PartialEq, Eq)]
pub enum ReadError {
    /// The line (1-based) is damaged, out of chain or outside schema 1.
    Corrupt { line: usize, detail: String },
    /// The line carries a schema newer than this kit reads.
    SchemaAhead { line: usize, schema: u64 },
}

/// The valid prefix and, if reading stopped early, why.
#[derive(Clone, Debug, PartialEq)]
pub struct Read {
    pub ledger: Ledger,
    pub error: Option<ReadError>,
}

/// Raw SHA-256 digest of `bytes`.
pub fn sha256_bytes(bytes: &[u8]) -> [u8; 32] {
    Sha256::digest(bytes).into()
}

/// Lowercase hex sha256.
#[inline(never)]
pub fn sha256_hex(bytes: &[u8]) -> String {
    hex::encode(sha256_bytes(bytes))
}

/// An incremental sha256: the same lowercase hex as [`sha256_hex`] over the
/// concatenated chunks, without holding the bytes (a bounded buffer).
#[derive(Default)]
pub struct StreamHasher(Sha256);

impl StreamHasher {
    pub fn new() -> Self {
        Self::default()
    }

    pub fn update(&mut self, chunk: &[u8]) {
        self.0.update(chunk);
    }

    pub fn finish_hex(self) -> String {
        hex::encode(self.0.finalize())
    }
}

/// Canonical JSON bytes of a value (keys sorted: `serde_json::Map` is
/// ordered, compact output).
#[inline(never)]
pub fn canonical(value: &Value) -> Vec<u8> {
    serde_json::to_vec(value).expect("a JSON value always serialises")
}

fn record_hash(object: &Map<String, Value>) -> String {
    let mut unsealed = object.clone();
    unsealed.remove("hash");
    sha256_hex(&canonical(&Value::Object(unsealed)))
}

fn corrupt(line: usize, detail: impl ToString) -> ReadError {
    ReadError::Corrupt {
        line,
        detail: detail.to_string(),
    }
}

fn read_line(
    bytes: &[u8],
    line: usize,
    run: &str,
    ledger: &Ledger,
    entered: &mut BTreeSet<String>,
) -> Result<Record, ReadError> {
    if bytes.is_empty() {
        return Err(corrupt(line, "blank line"));
    }
    let value: Value = serde_json::from_slice(bytes)
        .map_err(|e| corrupt(line, alloc::format!("not JSON: {e}")))?;
    let Value::Object(object) = &value else {
        return Err(corrupt(line, "record is not a JSON object"));
    };
    // A newer schema may change the envelope, canonical form or hash rule:
    // judge it before any of those (§5 "상위 버전 레코드 → schema_ahead").
    if let Some(schema) = object.get("schema").and_then(Value::as_u64)
        && schema > SCHEMA
    {
        return Err(ReadError::SchemaAhead { line, schema });
    }
    if canonical(&value) != bytes {
        return Err(corrupt(line, "record is not in canonical form"));
    }
    let seq = object.get("seq").and_then(Value::as_u64);
    if seq != Some(ledger.records.len() as u64 + 1) {
        return Err(corrupt(line, "seq is not contiguous"));
    }
    if object.get("prev_hash").and_then(Value::as_str) != Some(ledger.tail_hash()) {
        return Err(corrupt(line, "prev_hash does not name the previous record"));
    }
    if object.get("hash").and_then(Value::as_str) != Some(record_hash(object).as_str()) {
        return Err(corrupt(line, "hash does not match the record"));
    }
    if object.get("schema").and_then(Value::as_u64) != Some(SCHEMA) {
        return Err(corrupt(line, "schema is missing or unsupported"));
    }
    let envelope: Envelope = serde_json::from_value(value.clone())
        .map_err(|e| corrupt(line, alloc::format!("envelope: {e}")))?;
    if envelope.run != run {
        return Err(corrupt(line, "record names another run"));
    }
    let first = ledger.records.is_empty();
    if first != (envelope.kind == "run.created") {
        return Err(corrupt(
            line,
            "run.created must be the first record and only the first",
        ));
    }
    let payload = if envelope.kind == "cost.call" {
        parse_cost_call(envelope.payload)
            .map(Payload::CostCall)
            .map_err(|e| match e {
                CostCallError::Corrupt(detail) => corrupt(line, detail),
                CostCallError::SchemaAhead(schema) => ReadError::SchemaAhead { line, schema },
            })?
    } else {
        parse_payload(&envelope.kind, envelope.payload).map_err(|e| corrupt(line, e))?
    };
    // A render describes an invocation the run entered (`node.entered` or the
    // `to_invocation` of an `edge.taken`) earlier in the ledger; one naming
    // an invocation nothing entered points at nothing.
    match &payload {
        Payload::NodeEntered(e) => {
            entered.insert(e.invocation.clone());
        }
        Payload::EdgeTaken(e) => {
            entered.insert(e.to_invocation.clone());
        }
        Payload::RenderEmitted(e) if !entered.contains(&e.invocation) => {
            return Err(corrupt(
                line,
                alloc::format!(
                    "render.emitted names invocation {:?} that was never entered",
                    e.invocation
                ),
            ));
        }
        _ => {}
    }
    Ok(Record {
        seq: envelope.seq,
        ts: envelope.ts,
        kind: envelope.kind,
        task: envelope.task,
        attempt: envelope.attempt,
        actor: envelope.actor,
        payload,
        hash: envelope.hash,
    })
}

pub fn find_line_end<E>(
    bytes: &[u8],
    mut checkpoint: impl FnMut() -> Result<(), E>,
) -> Result<Option<usize>, E> {
    const CHUNK: usize = 8192;
    for (index, chunk) in bytes.chunks(CHUNK).enumerate() {
        checkpoint()?;
        if let Some(offset) = chunk.iter().position(|byte| *byte == b'\n') {
            return Ok(Some(index * CHUNK + offset));
        }
    }
    Ok(None)
}

/// Validate the ledger bytes of `run`.
pub fn read(bytes: &[u8], run: &str) -> Read {
    match read_interruptible(bytes, run, || Ok::<_, core::convert::Infallible>(())) {
        Ok(read) => read,
        Err(never) => match never {},
    }
}

pub fn read_interruptible<E>(
    bytes: &[u8],
    run: &str,
    mut checkpoint: impl FnMut() -> Result<(), E>,
) -> Result<Read, E> {
    checkpoint()?;
    let mut ledger = Ledger::default();
    if bytes.is_empty() {
        return Ok(Read {
            ledger,
            error: Some(corrupt(1, "empty ledger")),
        });
    }
    let mut rest = bytes;
    let mut line = 0;
    let mut entered = BTreeSet::new();
    while !rest.is_empty() {
        line += 1;
        let Some(end) = find_line_end(rest, &mut checkpoint)? else {
            return Ok(Read {
                ledger,
                error: Some(corrupt(line, "last record has no line end")),
            });
        };
        let record = read_line(&rest[..end], line, run, &ledger, &mut entered);
        checkpoint()?;
        match record {
            Ok(record) => ledger.records.push(record),
            Err(error) => {
                return Ok(Read {
                    ledger,
                    error: Some(error),
                });
            }
        }
        rest = &rest[end + 1..];
    }
    Ok(Read {
        ledger,
        error: None,
    })
}

/// Seal `unsealed` (an envelope without `seq`, `prev_hash` and `hash`) as the
/// next record of the valid ledger `bytes` and return the line to append
/// (with its LF). The result is re-read so a writer can never append a
/// record this kit would itself reject.
pub fn seal_next(bytes: &[u8], run: &str, unsealed: Map<String, Value>) -> Result<Vec<u8>, String> {
    seal(bytes, read(bytes, run), run, unsealed)
}

/// Seal the first record of a new run (`start`): `run.created` against
/// [`GENESIS`], re-read like any other. [`seal_next`] keeps refusing an
/// empty ledger — no bytes is never an appendable (or empty) run.
pub fn seal_genesis(run: &str, unsealed: Map<String, Value>) -> Result<Vec<u8>, String> {
    if unsealed.get("type").and_then(Value::as_str) != Some("run.created") {
        return Err("the first record of a run is run.created".into());
    }
    let empty = Read {
        ledger: Ledger::default(),
        error: None,
    };
    seal(b"", empty, run, unsealed)
}

fn seal(
    bytes: &[u8],
    current: Read,
    run: &str,
    unsealed: Map<String, Value>,
) -> Result<Vec<u8>, String> {
    if let Some(error) = current.error {
        return Err(alloc::format!("ledger is not appendable: {error:?}"));
    }
    // §5·§13(d): an enumerated free-string field that is secret-shaped
    // refuses the whole record — no original and no masked copy is sealed.
    if let Some(path) = crate::secret::secret_field(&unsealed) {
        return Err(alloc::format!("{}{path}", crate::secret::SECRET_REFUSAL));
    }
    let mut object = unsealed;
    object.insert(
        "seq".into(),
        Value::from(current.ledger.records.len() as u64 + 1),
    );
    object.insert(
        "prev_hash".into(),
        Value::from(current.ledger.tail_hash().to_string()),
    );
    object.remove("hash");
    let hash = record_hash(&object);
    object.insert("hash".into(), Value::from(hash));
    let mut line = canonical(&Value::Object(object));
    line.push(b'\n');

    let mut combined = Vec::with_capacity(bytes.len() + line.len());
    combined.extend_from_slice(bytes);
    combined.extend_from_slice(&line);
    match read(&combined, run).error {
        None => Ok(line),
        Some(error) => Err(alloc::format!("sealed record is invalid: {error:?}")),
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn a_float_that_a_lossy_parser_misreads_round_trips_byte_exact() {
        // Stage P (2026-10-29): `0.39221920000000005` read back as
        // `0.3922192000000001` made the seal-time re-read refuse its own
        // record; the parser must round-trip exactly (§5 바이트 형식).
        for f in [
            0.39221920000000005_f64,
            0.10949994800000001,
            0.09462376300000001,
            0.36618596400000003,
        ] {
            let line = canonical(&serde_json::json!({ "usd": f }));
            let back: Value = serde_json::from_slice(&line).unwrap();
            assert_eq!(canonical(&back), line, "{f} does not round-trip");
        }
    }
    use serde_json::json;

    const RUN: &str = "0192f3a4-5b6c-7000-8000-000000000001";

    fn created() -> Map<String, Value> {
        let value = json!({
            "ts": "t", "type": "run.created", "run": RUN, "schema": 1,
            "actor": {"kind": "human"},
            "payload": {
                "kit_version": "v", "render_format": "r", "pricing_digest": "p",
                "prompt_protocol_digest": "q", "providers": [],
                "host_compat": {"host": "generic", "registered": false, "roles": []},
                "enforcement": "none", "integration_base_oid": "a",
                "cost": {"coverage": "controller_spawned_only"}
            }
        });
        value.as_object().unwrap().clone()
    }

    fn blocked() -> Map<String, Value> {
        json!({"ts": "t", "type": "run.blocked", "run": RUN, "schema": 1,
               "actor": {"kind": "controller"}, "payload": {"reason": "io"}})
        .as_object()
        .unwrap()
        .clone()
    }

    fn two_records() -> Vec<u8> {
        assert!(
            seal_next(b"", RUN, created()).is_err(),
            "an empty ledger is not appendable"
        );
        let mut bytes = Vec::new();
        let mut first = created();
        first.insert("seq".into(), Value::from(1u64));
        first.insert("prev_hash".into(), Value::from(GENESIS));
        let hash = record_hash(&first);
        first.insert("hash".into(), Value::from(hash));
        bytes.extend(canonical(&Value::Object(first)));
        bytes.push(b'\n');
        let line = seal_next(&bytes, RUN, blocked()).unwrap();
        bytes.extend(line);
        bytes
    }

    /// Guard `test_ledger_writer_refuses_secret_shaped_free_strings_in_every_enumerated_field`
    /// (design §5·§13(d), v2.10 high 1): every enumerated free-string field
    /// with a secret-shaped value makes `seal_next` refuse the record; the
    /// error names the field path and never the text.
    #[test]
    fn test_ledger_writer_refuses_secret_shaped_free_strings_in_every_enumerated_field() {
        let bytes = two_records();
        let verifier = json!({"kind": "test", "target": "t"});
        let secret = "deploy with password=hunter2";
        let ok = "adds a flag";
        let item = |requirement: &str| json!({"spec_id": "S", "requirement": requirement, "verifier": verifier});
        let delta = |before: &str, after: &str| {
            json!({"kind": "modified", "spec_id": "S",
            "requirement_before": before, "requirement_after": after, "verifier": verifier})
        };
        let confirmed = |items: Value| {
            json!({"rev": 2, "supersedes_rev": 1, "delta_digest": "d",
            "artifact_digest": "d", "items": items,
            "authorized_by": {"kind": "human", "channel": "chat"}, "recorded_by": {"kind": "agent"}})
        };
        let observed = |items: Value| {
            json!({"observation_seq": 1, "artifact_digest": "d", "delta_digest": "d",
            "secret_shaped": false, "items": items})
        };
        let rejected = |errors: Value| json!({"reason": "schema_invalid", "errors": errors});
        let error = |got: &str| json!({"path": "/x", "expected": "string", "got": got});
        let mut bundle = json!({"profile": {"policy": {"verify": {"stacks": "all"}, "require_gates": "warn",
            "require_gates_reason": secret}}});
        bundle["graph"] = json!({});
        let mut cases = alloc::vec![
            ("bundle.pinned", bundle),
            (
                "evidence.command",
                json!({"argv": ["mysql", "-phunter2"], "argv_redacted": false})
            ),
            (
                "evidence.command",
                json!({"argv": ["env", "MYSQL_PWD=hunter2", "mysql"], "argv_redacted": false})
            ),
            (
                "evidence.verify",
                json!({"sha": "a", "tree_hash": "b", "result": "error", "reason": secret,
                "flaky": false})
            ),
            (
                "handoff.written",
                json!({"path": "h", "sha256": "d", "checkpoint_seq": 1, "final": true,
                "valid": false, "reason": secret})
            ),
            (
                "route.recorded",
                json!({"schema": 1, "choice": "bugfix@1", "considered": ["bugfix@1"],
                "reason": secret, "supersedes": null})
            ),
        ];
        // every enumerated field, in the first and in a later position
        for items in [json!([item(secret)]), json!([item(ok), item(secret)])] {
            cases.push((
                "spec.baselined",
                json!({"rev": 1, "cause": "initial", "artifact_path": "s",
                "artifact_digest": "d", "items": items}),
            ));
        }
        // the entry-skill C0 trace (2026-10-29): assumption id·text·source and decision sources
        for trace in [
            json!({"assumptions": [{"id": "A1", "text": secret, "source": "agent"}]}),
            json!({"assumptions": [{"id": "A1", "text": ok, "source": "doc password=hunter2"}]}),
            json!({"assumptions": [{"id": "password=hunter2", "text": ok, "source": "agent"}]}),
            json!({"decision_sources": [ok, secret]}),
        ] {
            let mut payload = json!({"rev": 1, "cause": "initial", "artifact_path": "s",
                "artifact_digest": "d", "items": [item(ok)]});
            for (key, value) in trace.as_object().unwrap() {
                payload[key] = value.clone();
            }
            cases.push(("spec.baselined", payload));
        }
        for items in [
            json!([delta(secret, ok)]),
            json!([delta(ok, secret)]),
            json!([delta(ok, ok), delta(ok, secret)]),
            json!([delta(ok, ok), delta(secret, ok)]),
        ] {
            cases.push(("spec.delta_confirmed", confirmed(items.clone())));
            cases.push(("spec.observed", observed(items)));
        }
        for errors in [json!([error(secret)]), json!([error(ok), error(secret)])] {
            cases.push(("plan.rejected", rejected(errors)));
        }
        // v2.10.12 §5: every declared string of a stack pin, in a later stack.
        let stack = |key: &str, value: Value| {
            let mut s = json!({"id": "a", "profile": "python", "root": ".", "provision_root": ".",
                "depends_on": []});
            s[key] = value;
            s
        };
        for (key, value) in [
            ("id", json!(secret)),
            ("profile", json!(secret)),
            ("root", json!(secret)),
            ("provision_root", json!(secret)),
            ("depends_on", json!(["a", secret])),
        ] {
            let stacks = json!([stack("depends_on", json!([])), stack(key, value)]);
            cases.push((
                "bundle.pinned",
                json!({"graph": {}, "profile": {"stacks": stacks,
                    "policy": {"verify": {"stacks": "all"}, "require_gates": "warn"}}}),
            ));
        }
        for (kind, payload) in cases {
            let record = json!({"ts": "t", "type": kind, "run": RUN, "schema": 1,
                                "actor": {"kind": "controller"}, "payload": payload});
            let error = seal_next(&bytes, RUN, record.as_object().unwrap().clone()).unwrap_err();
            assert!(
                error.starts_with(crate::secret::SECRET_REFUSAL),
                "{kind}: {error}"
            );
            assert!(!error.contains("hunter2"), "{kind}: {error}");
        }
    }

    #[test]
    fn verify_observation_gate_ids_are_secret_checked_before_sealing() {
        let bytes = two_records();
        let mut record = json!({
            "ts": "t", "type": "evidence.verify", "run": RUN, "schema": 1,
            "actor": {"kind": "controller"},
            "payload": {"sha": "a", "tree_hash": "b", "result": "green", "flaky": false,
                "observed": [{"gate": "e2e", "outcome": "fail", "flaky": null},
                             {"gate": "lint", "outcome": "green", "flaky": null}]},
        });
        assert!(seal_next(&bytes, RUN, record.as_object().unwrap().clone()).is_ok());
        record["payload"]["observed"][1]["gate"] = json!("password=hunter2");
        let error = seal_next(&bytes, RUN, record.as_object().unwrap().clone()).unwrap_err();
        assert!(error.starts_with(crate::secret::SECRET_REFUSAL));
        assert!(error.contains("payload.observed[1].gate"));
        assert!(!error.contains("hunter2"));
    }

    #[test]
    fn canonical_form_sorts_keys_bytewise_and_is_compact() {
        // Fails if a dependency enables serde_json `preserve_order`.
        let value: Value =
            serde_json::from_str(r#"{"b": 1, "a": {"y": [1, 2], "x": "é"}}"#).unwrap();
        assert_eq!(
            canonical(&value),
            r#"{"a":{"x":"é","y":[1,2]},"b":1}"#.as_bytes()
        );
    }

    #[test]
    fn sealed_records_read_back() {
        let bytes = two_records();
        let read = read(&bytes, RUN);
        assert_eq!(read.error, None);
        assert_eq!(read.ledger.records.len(), 2);
        assert_eq!(read.ledger.records[1].seq, 2);
    }

    #[test]
    fn empty_and_torn_ledgers_are_corrupt_not_empty() {
        assert!(matches!(
            read(b"", RUN).error,
            Some(ReadError::Corrupt { line: 1, .. })
        ));
        let bytes = two_records();
        let torn = &bytes[..bytes.len() - 1];
        let read = read(torn, RUN);
        assert_eq!(read.ledger.records.len(), 1);
        assert!(matches!(
            read.error,
            Some(ReadError::Corrupt { line: 2, .. })
        ));
    }

    #[test]
    fn a_flipped_byte_breaks_the_chain() {
        let bytes = two_records();
        let text = String::from_utf8(bytes)
            .unwrap()
            .replace("\"io\"", "\"timeout\"");
        let read = read(text.as_bytes(), RUN);
        assert_eq!(read.ledger.records.len(), 1);
        assert!(matches!(
            read.error,
            Some(ReadError::Corrupt { line: 2, .. })
        ));
    }

    #[test]
    fn another_runs_ledger_is_corrupt_here() {
        let bytes = two_records();
        assert!(matches!(
            read(&bytes, "0192f3a4-5b6c-7000-8000-000000000002").error,
            Some(ReadError::Corrupt { line: 1, .. })
        ));
    }
}
