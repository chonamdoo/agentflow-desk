//! Ledger reading (PR 2, af-core) on arbitrary bytes. Oracles: no panic;
//! `next()` is deterministic (INV-2) and equals the fold of the valid prefix
//! when reading succeeds; the column's last Decision equals `decide_read`;
//! sealing onto any read result never panics.
#![no_main]

use af_core::ledger::{self, Read};
use af_core::next;
use libfuzzer_sys::fuzz_target;

const RUN: &str = "0192f3a4-5b6c-7001-8000-000000000001";

fuzz_target!(|data: &[u8]| {
    let read: Read = ledger::read(data, RUN);
    let decision = next::next(data, RUN);
    assert_eq!(
        decision,
        next::next(data, RUN),
        "next() is not deterministic"
    );
    assert_eq!(decision, next::decide_read(&read));
    if read.error.is_none() {
        let column = next::column(&read.ledger.records);
        assert_eq!(column.last(), Some(&decision), "column and next() disagree");
        let _ = next::needs_blocked_record(&read.ledger.records, &column, &decision);
        let _ = next::verify_job(&read.ledger.records);
    }
    let mut unsealed = serde_json::Map::new();
    unsealed.insert("type".into(), "run.blocked".into());
    let _ = ledger::seal_next(data, RUN, unsealed);
});
