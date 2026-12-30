use rusqlite::{Connection, OptionalExtension, params};

use crate::error::DbError;

pub const MAX_SEARCH_ROWID: i64 = i64::MAX / 2;
pub const ITEM_SEARCH_BACKFILL_BATCH_ROWS: usize = 250;
pub const ITEM_SEARCH_BACKFILL_MAX_CHARS: usize = 250_000;
pub const ITEM_SEARCH_SCOPED_FTS_PROBE_LIMIT: usize = 256;
pub const MAX_QUERY_BIGRAMS: usize = 64;
pub const MAX_QUERY_TRIGRAMS: usize = 64;

const BASE36: &[u8; 36] = b"0123456789abcdefghijklmnopqrstuvwxyz";

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum SearchIndexKind {
    Bigram,
    Trigram,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct ItemSearchBackfillState {
    pub unindexed_upper_rowid: i64,
    pub target_rowid: i64,
    pub done: bool,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct ItemSearchBackfillOutcome {
    pub indexed_rows: usize,
    pub unindexed_upper_rowid: i64,
    pub target_rowid: i64,
    pub done: bool,
}

pub fn to_inverted_search_rowid(item_rowid: i64) -> Option<i64> {
    if item_rowid > 0 && item_rowid < MAX_SEARCH_ROWID {
        Some(MAX_SEARCH_ROWID - item_rowid)
    } else {
        None
    }
}

pub fn encode_bigram_key(a: char, b: char) -> u64 {
    ((u64::from(a)) << 21) | u64::from(b)
}

fn push_base36(out: &mut String, mut value: u64) {
    if value == 0 {
        out.push('0');
        return;
    }
    let mut buf = [0u8; 13];
    let mut len = 0usize;
    while value > 0 {
        buf[len] = BASE36[(value % 36) as usize];
        value /= 36;
        len += 1;
    }
    while len > 0 {
        len -= 1;
        out.push(buf[len] as char);
    }
}

fn collect_unique_bigrams(folded_text: &str, out: &mut Vec<u64>) {
    let mut chars = folded_text.chars();
    let Some(mut prev) = chars.next() else {
        return;
    };
    for cur in chars {
        out.push(encode_bigram_key(prev, cur));
        prev = cur;
    }
}

fn collect_ascii_trigrams(folded_text: &str, out: &mut Vec<[u8; 3]>) {
    let bytes = folded_text.as_bytes();
    let mut run_start = 0usize;
    let mut idx = 0usize;
    while idx <= bytes.len() {
        let is_alnum = idx < bytes.len() && bytes[idx].is_ascii_alphanumeric();
        if !is_alnum {
            if idx - run_start >= 3 {
                for start in run_start..=(idx - 3) {
                    out.push([bytes[start], bytes[start + 1], bytes[start + 2]]);
                }
            }
            run_start = idx + 1;
        }
        idx += 1;
    }
}

pub fn encode_bigram_doc(folded_text: &str) -> String {
    let mut grams = Vec::with_capacity(folded_text.len().min(512));
    collect_unique_bigrams(folded_text, &mut grams);
    if grams.is_empty() {
        return String::new();
    }
    grams.sort_unstable();
    grams.dedup();
    let mut out = String::with_capacity(grams.len() * 6);
    for (idx, gram) in grams.iter().enumerate() {
        if idx > 0 {
            out.push(' ');
        }
        push_base36(&mut out, *gram);
    }
    out
}

pub fn encode_trigram_doc(folded_text: &str) -> String {
    let mut grams = Vec::with_capacity(folded_text.len().min(512));
    collect_ascii_trigrams(folded_text, &mut grams);
    if grams.is_empty() {
        return String::new();
    }
    grams.sort_unstable();
    grams.dedup();
    let mut out = String::with_capacity(grams.len() * 4);
    for (idx, gram) in grams.iter().enumerate() {
        if idx > 0 {
            out.push(' ');
        }
        out.push(gram[0] as char);
        out.push(gram[1] as char);
        out.push(gram[2] as char);
    }
    out
}

pub fn build_bigram_match_expr(terms: &[String]) -> Option<String> {
    let mut grams = Vec::new();
    for term in terms {
        collect_unique_bigrams(term, &mut grams);
    }
    if grams.is_empty() {
        return None;
    }
    grams.sort_unstable();
    grams.dedup();
    if grams.len() > MAX_QUERY_BIGRAMS {
        grams.truncate(MAX_QUERY_BIGRAMS);
    }
    let mut out = String::with_capacity(grams.len() * 8);
    for (idx, gram) in grams.iter().enumerate() {
        if idx > 0 {
            out.push(' ');
        }
        out.push('"');
        push_base36(&mut out, *gram);
        out.push('"');
    }
    Some(out)
}

pub fn build_trigram_match_expr(terms: &[String]) -> Option<String> {
    if !terms.iter().all(|t| t.is_ascii()) {
        return None;
    }
    let mut grams = Vec::new();
    for term in terms {
        collect_ascii_trigrams(term, &mut grams);
    }
    if grams.is_empty() {
        return None;
    }
    grams.sort_unstable();
    grams.dedup();
    if grams.len() > MAX_QUERY_TRIGRAMS {
        grams.truncate(MAX_QUERY_TRIGRAMS);
    }
    let mut out = String::with_capacity(grams.len() * 6);
    for (idx, gram) in grams.iter().enumerate() {
        if idx > 0 {
            out.push(' ');
        }
        out.push('"');
        out.push(gram[0] as char);
        out.push(gram[1] as char);
        out.push(gram[2] as char);
        out.push('"');
    }
    Some(out)
}

pub fn has_bigram_index_on_conn(conn: &Connection) -> Result<bool, DbError> {
    let mut stmt = conn.prepare_cached(
        "SELECT 1 FROM sqlite_master WHERE type = 'table' AND name = 'item_search_bigram_fts' LIMIT 1",
    )?;
    Ok(stmt.query_row([], |_| Ok(())).optional()?.is_some())
}

pub fn has_trigram_index_on_conn(conn: &Connection) -> Result<bool, DbError> {
    let mut stmt = conn.prepare_cached(
        "SELECT 1 FROM sqlite_master WHERE type = 'table' AND name = 'item_search_trigram_fts' LIMIT 1",
    )?;
    Ok(stmt.query_row([], |_| Ok(())).optional()?.is_some())
}

pub fn read_bigram_backfill_state_on_conn(
    conn: &Connection,
) -> Result<Option<ItemSearchBackfillState>, DbError> {
    let mut has_stmt = conn.prepare_cached(
        "SELECT 1 FROM sqlite_master WHERE type = 'table' AND name = 'item_search_bigram_state' LIMIT 1",
    )?;
    if has_stmt.query_row([], |_| Ok(())).optional()?.is_none() {
        return Ok(None);
    }
    if !has_bigram_index_on_conn(conn)? {
        return Ok(None);
    }
    let mut stmt = conn.prepare_cached(
        "SELECT unindexed_upper_rowid, target_rowid, done FROM item_search_bigram_state WHERE id = 1",
    )?;
    let row = stmt
        .query_row([], |r| {
            Ok(ItemSearchBackfillState {
                unindexed_upper_rowid: r.get(0)?,
                target_rowid: r.get(1)?,
                done: r.get::<_, i64>(2)? != 0,
            })
        })
        .optional()?;
    Ok(row)
}

pub fn delete_bigram_row_on_conn(conn: &Connection, item_rowid: i64) -> Result<(), DbError> {
    let Some(inv_rowid) = to_inverted_search_rowid(item_rowid) else {
        return Ok(());
    };
    let mut stmt = conn.prepare_cached("DELETE FROM item_search_bigram_fts WHERE rowid = ?1")?;
    stmt.execute(params![inv_rowid])?;
    if has_trigram_index_on_conn(conn)? {
        let mut tri_stmt =
            conn.prepare_cached("DELETE FROM item_search_trigram_fts WHERE rowid = ?1")?;
        tri_stmt.execute(params![inv_rowid])?;
    }
    Ok(())
}

pub fn replace_bigram_row_on_conn(
    conn: &Connection,
    item_rowid: i64,
    folded_text: &str,
    delete_first: bool,
) -> Result<(), DbError> {
    let Some(inv_rowid) = to_inverted_search_rowid(item_rowid) else {
        return Ok(());
    };
    if delete_first {
        let mut del_stmt =
            conn.prepare_cached("DELETE FROM item_search_bigram_fts WHERE rowid = ?1")?;
        del_stmt.execute(params![inv_rowid])?;
    }
    let grams = encode_bigram_doc(folded_text);
    if !grams.is_empty() {
        let mut ins_stmt = conn
            .prepare_cached("INSERT INTO item_search_bigram_fts (rowid, grams) VALUES (?1, ?2)")?;
        ins_stmt.execute(params![inv_rowid, grams])?;
    }
    if has_trigram_index_on_conn(conn)? {
        if delete_first {
            let mut del_tri =
                conn.prepare_cached("DELETE FROM item_search_trigram_fts WHERE rowid = ?1")?;
            del_tri.execute(params![inv_rowid])?;
        }
        let tri_grams = encode_trigram_doc(folded_text);
        if !tri_grams.is_empty() {
            let mut ins_tri = conn.prepare_cached(
                "INSERT INTO item_search_trigram_fts (rowid, grams) VALUES (?1, ?2)",
            )?;
            ins_tri.execute(params![inv_rowid, tri_grams])?;
        }
    }
    Ok(())
}
