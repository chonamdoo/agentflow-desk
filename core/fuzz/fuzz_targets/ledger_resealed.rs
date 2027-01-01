//! Ledger reading past the hash chain (PR 2, af-core; INV-1/2/6). Random bytes
//! almost never pass the chain check, so each input line that is a JSON
//! object is taken as an unsealed record (its `seq`, `prev_hash`, `hash` are
//! dropped, `run` is set) and sealed with `seal_genesis`/`seal_next` — the
//! fuzzer then explores the payload schemas and `next()` itself.
//!
//! Oracles: no panic; every sealed ledger reads back whole (seal re-reads);
//! `next()` is deterministic and equals the column's last Decision; replay
//! never panics; and flipping any one byte of line k makes the read stop
//! with an error at line ≤ k, keeping at most k−1 records (INV-6).
#![no_main]

use af_core::ledger;
use af_core::next;
use af_core::replay;
use libfuzzer_sys::fuzz_target;
use serde_json::Value;

const RUN: &str = "0192f3a4-5b6c-7001-8000-000000000001";

fuzz_target!(|data: &[u8]| {
    // The last two bytes choose the flipped byte; the rest are the records.
    if data.len() < 2 {
        return;
    }
    let (body, tail) = data.split_at(data.len() - 2);
    let flip_at = usize::from(u16::from_le_bytes([tail[0], tail[1]]));

    let mut bytes: Vec<u8> = Vec::new();
    let mut line_ends: Vec<usize> = Vec::new();
    for line in body.split(|b| *b == b'\n') {
        let Ok(Value::Object(mut object)) = serde_json::from_slice::<Value>(line) else {
            continue;
        };
        for key in ["seq", "prev_hash", "hash"] {
            object.remove(key);
        }
        object.insert("run".into(), RUN.into());
        let sealed = if bytes.is_empty() {
            ledger::seal_genesis(RUN, object)
        } else {
            ledger::seal_next(&bytes, RUN, object)
        };
        if let Ok(line) = sealed {
            bytes.extend_from_slice(&line);
            line_ends.push(bytes.len());
        }
    }
    if bytes.is_empty() {
        return;
    }

    let read = ledger::read(&bytes, RUN);
    assert!(
        read.error.is_none(),
        "a sealed ledger does not read back: {:?}",
        read.error
    );
    assert_eq!(read.ledger.records.len(), line_ends.len());
    let decision = next::next(&bytes, RUN);
    assert_eq!(
        decision,
        next::next(&bytes, RUN),
        "next() is not deterministic"
    );
    let column = next::column(&read.ledger.records);
    assert_eq!(column.last(), Some(&decision));
    let _ = replay::replay(&bytes, RUN, "2.0.0-alpha.0");

    // INV-6: one flipped byte is never read past.
    let at = flip_at % bytes.len();
    let line = line_ends
        .iter()
        .position(|end| at < *end)
        .expect("at is inside a line")
        + 1;
    let mut damaged = bytes.clone();
    damaged[at] ^= 0x01;
    let back = ledger::read(&damaged, RUN);
    assert!(
        back.error.is_some(),
        "a flipped byte at {at} (line {line}) was read as valid"
    );
    assert!(
        back.ledger.records.len() < line,
        "a flipped byte in line {line} kept {} records",
        back.ledger.records.len()
    );
    assert_eq!(
        back.ledger.records[..],
        read.ledger.records[..back.ledger.records.len()]
    );
});
