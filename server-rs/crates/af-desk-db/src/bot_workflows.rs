use std::fs;
use std::path::{Component, Path, PathBuf};

use rusqlite::{Connection, OptionalExtension, params, types::Value as SqlVal, types::ValueRef};
use serde_json::{Map, Value, json};

use crate::migrate::{DbError, DeskDb};
use crate::read_bots::{get_bot_on_conn, row_to_workflow_run_json};
use crate::write::{append_event_on_conn, new_uuid, now_millis, sha256_lower_hex, with_write_tx};
use crate::write_bots::estop_epoch_on_conn;

pub mod personal;

pub const MAX_WORKFLOW_STEPS: usize = 64;
pub const MAX_WORKFLOW_SKILLS: usize = 24;
pub const MAX_TABULAR_INPUT_ROWS: usize = 10_000;
pub const MAX_TABULAR_INPUT_BYTES: usize = 4_194_304;
pub const MAX_TABULAR_OUTPUT_ROWS: usize = 50;
pub const MAX_HANDED_INPUT_BYTES: usize = 8_192;

const DEF_COLS: &str = "workflow_id,bot_id,version,definition_sha256,name,description,enabled,trigger_json,skill_ids_json,definition_json,created_at,updated_at";
const BAD_SQL: &str = "insert update delete drop create alter attach detach pragma vacuum reindex replace trigger load_extension recursive with values explain analyze begin commit rollback savepoint release join cross natural left right full inner outer union intersect except over window sqlite_master sqlite_schema";
const GOAL_KEYS: &[&str] = &[
    "goalPrompt",
    "question",
    "repoId",
    "taskSummary",
    "outputSchema",
    "approvalLabel",
];

fn jstr<'a>(v: &'a Value, k: &str) -> &'a str {
    v.get(k).and_then(Value::as_str).unwrap_or("")
}
fn jlen(v: &Value) -> usize {
    serde_json::to_vec(v).map(|b| b.len()).unwrap_or(0)
}
fn sf(c: impl Into<String>) -> (String, &'static str) {
    (c.into(), "FAILED")
}
fn bd(m: &str) -> DbError {
    DbError::InvalidInput {
        code: "invalid_workflow_definition",
        message: m.into(),
    }
}
fn br(m: &str) -> DbError {
    DbError::InvalidInput {
        code: "invalid_workflow_run",
        message: m.into(),
    }
}
fn nf(c: &'static str, m: String) -> DbError {
    DbError::NotFound {
        code: c,
        message: m,
    }
}
fn cf(c: &'static str, m: String) -> DbError {
    DbError::Conflict {
        code: c,
        message: m,
    }
}

fn has_row(c: &Connection, tbl: &str, col: &str, id: &str) -> Result<bool, DbError> {
    let q = format!("SELECT 1 FROM {tbl} WHERE {col}=?1 LIMIT 1");
    Ok(c.query_row(&q, [id], |r| r.get::<_, i64>(0))
        .optional()?
        .is_some())
}

fn check_estop(c: &Connection) -> Result<(), DbError> {
    let f: Option<String> = c
        .query_row(
            "SELECT value FROM desk_flags WHERE key='estop' LIMIT 1",
            [],
            |r| r.get(0),
        )
        .optional()?;
    let estop = matches!(f.as_deref(), Some("1" | "true" | "on"));
    let stop = af_protocol::policy::StopInput {
        estop,
        ..Default::default()
    };
    if let Some(reason) = af_protocol::policy::stop_decision(&stop) {
        return Err(DbError::Forbidden {
            code: reason.as_str(),
            message: "Desk E-STOP active".into(),
        });
    }
    Ok(())
}

fn bot_info(c: &Connection, bot_id: &str) -> Result<(String, i64), DbError> {
    let b = get_bot_on_conn(c, bot_id)?;
    Ok((
        jstr(&b, "botId").into(),
        b["policyEpoch"].as_i64().unwrap_or(1).max(1),
    ))
}

fn effective_policy_epoch(c: &Connection, bot_epoch: i64) -> Result<i64, DbError> {
    let estop_epoch = estop_epoch_on_conn(c)?.max(0);
    Ok(bot_epoch.max(1).saturating_add(estop_epoch))
}

fn opt_str(v: Option<&Value>, l: &str, max: usize, ok0: bool) -> Result<Option<String>, DbError> {
    let Some(v) = v.filter(|x| !x.is_null()) else {
        return Ok(None);
    };
    let s = v
        .as_str()
        .map(str::trim)
        .ok_or_else(|| bd(&format!("{l} str")))?;
    if (!ok0 && s.is_empty()) || s.chars().count() > max {
        return Err(bd(&format!("{l} len")));
    }
    Ok(Some(s.into()))
}

fn req_str(o: &Map<String, Value>, k: &str, max: usize) -> Result<String, DbError> {
    opt_str(o.get(k), k, max, false)?.ok_or_else(|| bd(&format!("{k} required")))
}

fn valid_id(raw: &str, l: &str, max: usize, run: bool) -> Result<String, DbError> {
    let t = raw.trim();
    if t.is_empty()
        || t.chars().count() > max
        || matches!(t, "." | "..")
        || t.contains(['/', '\\', '\0'])
    {
        return Err(if run {
            br(&format!("{l} bad"))
        } else {
            bd(&format!("{l} bad"))
        });
    }
    Ok(t.into())
}

fn valid_rel_path(raw: &str, l: &str) -> Result<String, DbError> {
    let (t, b) = (raw.trim(), raw.trim().as_bytes());
    let drv = b.get(1) == Some(&b':') && b.first().is_some_and(u8::is_ascii_alphabetic);
    let dot = af_protocol::policy::is_protected_write_target(t, &[])
        || t.split('/').any(|p| p.eq_ignore_ascii_case("agent-flow"));
    if t.is_empty() || t.starts_with('/') || t.contains(['\\', '\0']) || t.len() > 256 || drv || dot
    {
        return Err(bd(&format!("{l} unsafe")));
    }
    Ok(t.into())
}

fn valid_trigger(val: &Value) -> Result<Value, DbError> {
    let o = val.as_object().ok_or_else(|| bd("trigger object"))?;
    match jstr(val, "type") {
        "manual" => Ok(json!({ "type": "manual" })),
        "schedule" => {
            let mut out = json!({ "type": "schedule", "cron": req_str(o, "cron", 120)? });
            if let Some(tz) = opt_str(o.get("timezone"), "tz", 64, true)?.filter(|s| !s.is_empty())
            {
                out["timezone"] = Value::String(tz);
            }
            Ok(out)
        }
        "watch" => Ok(json!({ "type": "watch", "watchId": req_str(o, "watchId", 128)? })),
        "event" => Ok(json!({ "type": "event", "event": req_str(o, "event", 128)? })),
        x => Err(bd(&format!("trigger '{x}'"))),
    }
}

fn req_pred(v: Option<&Value>) -> Result<(), DbError> {
    let p = v
        .and_then(Value::as_object)
        .ok_or_else(|| bd("predicate"))?;
    req_str(p, "stateKey", 128)?;
    match p.get("op").and_then(Value::as_str).unwrap_or("") {
        "equals" | "not_equals" | "gt" | "gte" | "lt" | "lte" | "exists" | "non_empty" => Ok(()),
        _ => Err(bd("predicate op")),
    }
}

fn validate_steps(steps: &[Value]) -> Result<Vec<Value>, DbError> {
    if steps.is_empty() || steps.len() > MAX_WORKFLOW_STEPS {
        return Err(bd("steps count"));
    }
    for (idx, step) in steps.iter().enumerate() {
        let o = step.as_object().ok_or_else(|| bd("step object"))?;
        req_str(o, "stepName", 128)?;
        let reqs: &[&str] = match jstr(step, "kind") {
            "check" => {
                req_pred(o.get("predicate"))?;
                &[]
            }
            "file" => {
                valid_rel_path(&req_str(o, "relPath", 256)?, "relPath")?;
                match jstr(step, "mode") {
                    "read" | "write" => &["outputKey"],
                    _ => return Err(bd("file.mode")),
                }
            }
            "tabular_query" => match jstr(step, "inputFormat") {
                "csv" | "json" => &["sourceStateKey", "sql", "outputKey"],
                _ => return Err(bd("inputFormat")),
            },
            "connector_read" => &["connectorId", "operation", "outputKey"],
            "decide_rule" => {
                req_pred(o.get("predicate"))?;
                let ti = o["thenNextIndex"]
                    .as_u64()
                    .ok_or_else(|| bd("thenNextIndex"))? as usize;
                let ei = o["elseNextIndex"]
                    .as_u64()
                    .ok_or_else(|| bd("elseNextIndex"))? as usize;
                if ti <= idx
                    || ti > steps.len()
                    || ei <= idx
                    || ei > steps.len()
                    || steps[idx + 1..ti.max(ei)]
                        .iter()
                        .any(|s| jstr(s, "kind") == "check")
                {
                    return Err(bd("decide_rule jump"));
                }
                &[]
            }
            "code" => {
                if !req_str(o, "command", 64)?
                    .chars()
                    .all(|c| c.is_ascii_alphanumeric() || matches!(c, '.' | '_' | '-'))
                {
                    return Err(bd("command"));
                }
                valid_rel_path(&req_str(o, "scratchSubdir", 128)?, "scratchSubdir")?;
                &["outputKey"]
            }
            "ai" | "review" => &["goalPrompt", "outputKey"],
            "ask_owner" => &["question", "outputKey"],
            "delegate_af" => &["repoId", "taskSummary", "outputKey"],
            k => return Err(bd(&format!("step kind '{k}'"))),
        };
        for k in reqs {
            req_str(o, k, 2_048)?;
        }
    }
    Ok(steps.to_vec())
}

fn def_row_to_json(r: &rusqlite::Row<'_>) -> rusqlite::Result<Value> {
    let p = |i, fb: Value| {
        r.get::<_, String>(i)
            .ok()
            .and_then(|s| serde_json::from_str(&s).ok())
            .unwrap_or(fb)
    };
    Ok(json!({
        "workflowId": r.get::<_, String>(0)?, "botId": r.get::<_, String>(1)?, "version": r.get::<_, i64>(2)?,
        "definitionSha256": r.get::<_, String>(3)?, "name": r.get::<_, String>(4)?, "description": r.get::<_, String>(5)?,
        "enabled": r.get::<_, i64>(6)? != 0, "trigger": p(7, json!({ "type": "manual" })), "skillIds": p(8, json!([])),
        "definition": p(9, json!({})), "createdAt": r.get::<_, i64>(10)?, "updatedAt": r.get::<_, i64>(11)?
    }))
}

fn get_def_json(c: &Connection, bot_id: &str, wf_id: &str) -> Result<Value, DbError> {
    let q = format!(
        "SELECT {DEF_COLS} FROM workflow_definitions WHERE workflow_id=?1 AND bot_id=?2 LIMIT 1"
    );
    c.query_row(&q, params![wf_id, bot_id], def_row_to_json)
        .optional()?
        .ok_or_else(|| nf("workflow_not_found", format!("Workflow {wf_id} not found")))
}

pub(crate) fn get_definition_steps_on_conn(
    c: &Connection,
    wf_id: &str,
) -> Result<Option<Vec<Value>>, DbError> {
    let raw: Option<String> = c
        .query_row(
            "SELECT definition_json FROM workflow_definitions WHERE workflow_id=?1 LIMIT 1",
            [wf_id],
            |r| r.get(0),
        )
        .optional()?;
    Ok(raw
        .map(|s| serde_json::from_str::<Value>(&s))
        .transpose()?
        .and_then(|v| v["steps"].as_array().cloned()))
}

fn eval_pred(state: &Map<String, Value>, pred: &Value) -> bool {
    let (act, exp) = (state.get(jstr(pred, "stateKey")), pred.get("expected"));
    let eq = |a: &Value, b: &Value| {
        matches!((a.as_f64(), b.as_f64()), (Some(x), Some(y)) if a.is_number() && b.is_number() && (x - y).abs() < f64::EPSILON)
            || a == b
    };
    let nf = |v: Option<&Value>| v.and_then(Value::as_f64);
    match jstr(pred, "op") {
        "exists" => act.is_some_and(|v| !v.is_null()),
        "non_empty" => {
            matches!(act, Some(Value::String(s)) if !s.trim().is_empty())
                || matches!(act, Some(Value::Array(a)) if !a.is_empty())
                || matches!(act, Some(Value::Object(m)) if !m.is_empty())
        }
        "equals" => act.is_some_and(|a| exp.is_some_and(|e| eq(a, e))),
        "not_equals" => {
            !matches!((act, exp), (None, None))
                && !matches!((act, exp), (Some(a), Some(e)) if eq(a, e))
        }
        "gt" => nf(act).zip(nf(exp)).is_some_and(|(a, e)| a > e),
        "gte" => nf(act).zip(nf(exp)).is_some_and(|(a, e)| a >= e),
        "lt" => nf(act).zip(nf(exp)).is_some_and(|(a, e)| a < e),
        "lte" => nf(act).zip(nf(exp)).is_some_and(|(a, e)| a <= e),
        _ => false,
    }
}

fn check_tabular_sql(sql: &str) -> Result<(String, &'static str), &'static str> {
    let t = sql.trim();
    if t.contains('\0') {
        return Err("E_TABULAR_SQL_INVALID_CHAR");
    }
    if t.contains(';') {
        return Err("E_TABULAR_SQL_MULTI_STATEMENT");
    }
    if ["--", "/*", "||", "`", "[", "]"]
        .iter()
        .any(|p| t.contains(p))
        || !t.matches('\'').count().is_multiple_of(2)
    {
        return Err("E_TABULAR_SQL_FORBIDDEN_SYNTAX");
    }
    let st: String = t
        .split('\'')
        .enumerate()
        .map(|(i, s)| if i % 2 == 0 { s } else { " _s " })
        .collect();
    let w: Vec<String> = st
        .split(|c: char| !c.is_ascii_alphanumeric() && c != '_')
        .filter(|x| !x.is_empty())
        .map(str::to_ascii_lowercase)
        .collect();
    let fi = w.iter().position(|x| x == "from");
    match () {
        () if w.first().map(String::as_str) != Some("select") => {
            Err("E_TABULAR_SQL_READ_ONLY_REQUIRED")
        }
        () if w.iter().any(|x| {
            BAD_SQL.split_ascii_whitespace().any(|k| k == x)
                || x.starts_with("pragma_")
                || x.starts_with("sqlite_")
        }) =>
        {
            Err("E_TABULAR_SQL_FORBIDDEN_KEYWORD")
        }
        () if w.iter().filter(|x| x.as_str() == "select").count() != 1 => {
            Err("E_TABULAR_SQL_SUBQUERY_FORBIDDEN")
        }
        () if w.iter().filter(|x| x.as_str() == "from").count() != 1 => {
            Err("E_TABULAR_SQL_SINGLE_TABLE_REQUIRED")
        }
        _ => match fi.and_then(|i| w.get(i + 1)).map(String::as_str) {
            Some("rows") => Ok((t.into(), "rows")),
            Some("input") => Ok((t.into(), "input")),
            _ => Err("E_TABULAR_SQL_SINGLE_TABLE_REQUIRED"),
        },
    }
}

fn to_sql_val(val: Option<&Value>) -> SqlVal {
    match val {
        None | Some(Value::Null) => SqlVal::Null,
        Some(Value::String(s)) => SqlVal::Text(s.clone()),
        Some(Value::Bool(b)) => SqlVal::Integer(i64::from(*b)),
        Some(Value::Number(n)) => n
            .as_i64()
            .map(SqlVal::Integer)
            .or_else(|| n.as_f64().map(SqlVal::Real))
            .unwrap_or_else(|| SqlVal::Text(n.to_string())),
        Some(x) => SqlVal::Text(x.to_string()),
    }
}

fn parse_csv_cell(raw: &str) -> SqlVal {
    let x = raw.trim().trim_matches('"');
    x.parse::<i64>()
        .map(SqlVal::Integer)
        .or_else(|_| x.parse::<f64>().map(SqlVal::Real))
        .unwrap_or_else(|_| SqlVal::Text(x.into()))
}

fn parse_tabular_rows(
    step: &Value,
    state: &Map<String, Value>,
) -> Result<(Vec<String>, Vec<Vec<SqlVal>>), String> {
    let src = state.get(jstr(step, "sourceStateKey"));
    if jstr(step, "inputFormat") == "csv" {
        let s = src
            .and_then(Value::as_str)
            .ok_or("E_TABULAR_CSV_STRING_REQUIRED")?;
        if s.len() > MAX_TABULAR_INPUT_BYTES {
            return Err("E_TABULAR_INPUT_TOO_LARGE".into());
        }
        let mut lines = s.lines().filter(|l| !l.trim().is_empty());
        let cols = lines
            .next()
            .map(|h| {
                h.split(',')
                    .map(|c| c.trim().trim_matches('"').into())
                    .collect()
            })
            .unwrap_or_default();
        return Ok((
            cols,
            lines
                .map(|l| l.split(',').map(parse_csv_cell).collect())
                .collect(),
        ));
    }
    let v = match src {
        Some(Value::String(s)) if s.len() > MAX_TABULAR_INPUT_BYTES => {
            return Err("E_TABULAR_INPUT_TOO_LARGE".into());
        }
        Some(Value::String(s)) => {
            serde_json::from_str(s).map_err(|_| "E_TABULAR_JSON_ARRAY_REQUIRED")?
        }
        Some(v) => v.clone(),
        None => return Err("E_TABULAR_JSON_ARRAY_REQUIRED".into()),
    };
    let objs: Vec<&Map<String, Value>> = v
        .as_array()
        .ok_or("E_TABULAR_JSON_ARRAY_REQUIRED")?
        .iter()
        .filter_map(Value::as_object)
        .collect();
    let mut cols = Vec::new();
    for o in &objs {
        for k in o.keys() {
            if !cols.contains(k) {
                cols.push(k.clone());
            }
        }
    }
    Ok((
        cols.clone(),
        objs.into_iter()
            .map(|o| cols.iter().map(|k| to_sql_val(o.get(k))).collect())
            .collect(),
    ))
}

fn execute_tabular_query(
    step: &Value,
    state: &Map<String, Value>,
) -> Result<(Value, Value), String> {
    let (sql, table) = check_tabular_sql(jstr(step, "sql")).map_err(str::to_string)?;
    let (cols, rows) = parse_tabular_rows(step, state)?;
    if rows.len() > MAX_TABULAR_INPUT_ROWS {
        return Err("E_TABULAR_INPUT_TOO_MANY_ROWS".into());
    }
    let sq = |e: rusqlite::Error| format!("E_TABULAR_SQLITE:{e}");
    let mem = Connection::open_in_memory().map_err(sq)?;
    if cols.is_empty() {
        mem.execute_batch(&format!("CREATE TABLE {table} (__empty TEXT);"))
            .map_err(sq)?;
    } else {
        let cs = cols
            .iter()
            .map(|c| format!("\"{}\"", c.replace('"', "")))
            .collect::<Vec<_>>()
            .join(",");
        mem.execute_batch(&format!("CREATE TABLE {table} ({cs});"))
            .map_err(sq)?;
        let ph = vec!["?"; cols.len()].join(",");
        let mut ins = mem
            .prepare(&format!("INSERT INTO {table} ({cs}) VALUES ({ph})"))
            .map_err(sq)?;
        for r in rows {
            ins.execute(rusqlite::params_from_iter(r)).map_err(sq)?;
        }
    }
    mem.execute_batch("PRAGMA trusted_schema=OFF; PRAGMA query_only=ON;")
        .map_err(sq)?;
    let mr = step["maxRows"]
        .as_u64()
        .unwrap_or(MAX_TABULAR_OUTPUT_ROWS as u64)
        .clamp(1, MAX_TABULAR_OUTPUT_ROWS as u64) as usize;
    let mb = step["maxOutputBytes"]
        .as_u64()
        .unwrap_or(MAX_HANDED_INPUT_BYTES as u64)
        .clamp(64, MAX_HANDED_INPUT_BYTES as u64) as usize;
    let mut stmt = mem.prepare(&sql).map_err(sq)?;
    let names: Vec<String> = stmt
        .column_names()
        .into_iter()
        .map(ToString::to_string)
        .collect();
    let (mut it, mut out, mut trunc, mut bytes) =
        (stmt.query([]).map_err(sq)?, Vec::new(), false, 2usize);
    while let Some(row) = it.next().map_err(sq)? {
        if out.len() >= mr {
            trunc = true;
            break;
        }
        let mut obj = Map::new();
        for (i, c) in names.iter().enumerate() {
            let v = match row.get_ref(i).map_err(sq)? {
                ValueRef::Null => Value::Null,
                ValueRef::Integer(n) => json!(n),
                ValueRef::Real(f) => serde_json::Number::from_f64(f)
                    .map(Value::Number)
                    .unwrap_or(Value::Null),
                ValueRef::Text(t) => {
                    let s = String::from_utf8_lossy(t).into_owned();
                    if s.len() > mb {
                        return Err("E_TABULAR_CELL_TOO_LARGE".into());
                    }
                    Value::String(s)
                }
                ValueRef::Blob(_) => return Err("E_TABULAR_BLOB_FORBIDDEN".into()),
            };
            obj.insert(c.clone(), v);
        }
        let rv = Value::Object(obj);
        let rlen = jlen(&rv) + usize::from(!out.is_empty());
        if bytes + rlen > mb {
            trunc = true;
            break;
        }
        bytes += rlen;
        out.push(rv);
    }
    let out_v = Value::Array(out);
    let (n, b) = (out_v.as_array().map(Vec::len).unwrap_or(0), jlen(&out_v));
    Ok((
        json!({ "rows": out_v, "rowCount": n, "truncated": trunc, "outputBytes": b }),
        json!({ "rowCount": n, "outputBytes": b, "truncated": trunc }),
    ))
}

fn cap_value(value: Value, max_bytes: usize) -> (Value, usize, bool) {
    let raw = serde_json::to_string(&value).unwrap_or_else(|_| "null".into());
    if raw.len() <= max_bytes {
        return (value, raw.len(), false);
    }
    let mut cut = max_bytes.saturating_sub(48).min(raw.len());
    while cut > 0 && !raw.is_char_boundary(cut) {
        cut -= 1;
    }
    let env = json!({ "truncated": true, "preview": &raw[..cut] });
    let len = jlen(&env);
    (env, len, true)
}

fn exec_file_step(
    dir: Option<&Path>,
    step: &Value,
    rs: &mut RunState,
) -> Result<Value, (String, &'static str)> {
    let home = std::env::var("HOME").ok();
    exec_file_step_with_home(dir, home.as_deref(), step, rs)
}

fn exec_file_step_with_home(
    dir: Option<&Path>,
    home: Option<&str>,
    step: &Value,
    rs: &mut RunState,
) -> Result<Value, (String, &'static str)> {
    let mode = jstr(step, "mode");
    if mode == "write" && (rs.taint == 1 || rs.ceil <= 1) {
        return Err(("E_POLICY_ASK_CEILING".into(), "NEEDS_YOU"));
    }
    let root = dir.ok_or_else(|| sf("E_WF_WORKSPACE_UNAVAILABLE"))?;
    let rel =
        valid_rel_path(jstr(step, "relPath"), "relPath").map_err(|_| sf("E_WF_UNSAFE_PATH"))?;
    let workspace_root: PathBuf = root.join("bots").join(&rs.bot_id).join("workspace");
    let mut target: PathBuf = workspace_root.clone();
    for c in Path::new(&rel).components() {
        match c {
            Component::Normal(s) => target.push(s),
            _ => return Err(sf("E_WF_UNSAFE_PATH")),
        }
    }
    let Some(resolved_workspace) =
        af_protocol::policy::resolve_path_for_policy_strict(&workspace_root)
    else {
        return Err(sf("E_WF_UNSAFE_PATH"));
    };
    let Some(resolved_target) = af_protocol::policy::resolve_path_for_policy_strict(&target) else {
        return Err(sf("E_WF_UNSAFE_PATH"));
    };
    let login_dirs = af_protocol::policy::collect_protected_login_dirs_from_env(
        Some(root),
        home,
        af_protocol::policy::STANDARD_PROVIDER_HOME_ENV_VARS,
    );
    if af_protocol::policy::is_protected_write_target(&target.to_string_lossy(), &login_dirs)
        || af_protocol::policy::is_protected_write_target(
            &resolved_target.to_string_lossy(),
            &login_dirs,
        )
        || !resolved_target.starts_with(&resolved_workspace)
    {
        return Err(sf("E_WF_UNSAFE_PATH"));
    }
    let ok = jstr(step, "outputKey").to_string();
    if mode == "read" {
        let raw = fs::read_to_string(&target).map_err(|_| sf("E_WF_FILE_READ_FAILED"))?;
        let (capped, bytes, trunc) = cap_value(Value::String(raw), MAX_HANDED_INPUT_BYTES);
        rs.state.insert(ok, capped);
        return Ok(json!({ "bytes": bytes, "truncated": trunc }));
    }
    if let Some(p) = target.parent() {
        fs::create_dir_all(p).map_err(|_| sf("E_WF_FILE_WRITE_FAILED"))?;
    }
    let txt = match rs.state.get(jstr(step, "contentFromStateKey")) {
        Some(Value::String(s)) => s.clone(),
        Some(v) => serde_json::to_string(v).unwrap_or_default(),
        None => String::new(),
    };
    fs::write(&target, txt.as_bytes()).map_err(|_| sf("E_WF_FILE_WRITE_FAILED"))?;
    let out = json!({ "written": true, "bytes": txt.len() });
    rs.state.insert(ok, out.clone());
    Ok(out)
}

struct RunState {
    run_id: String,
    bot_id: String,
    wf_id: String,
    count: i64,
    comp: usize,
    cur: usize,
    seq: i64,
    state: Map<String, Value>,
    taint: i64,
    ceil: i64,
    policy_epoch: i64,
}

impl RunState {
    fn load(c: &Connection, rid: &str) -> Result<(Value, Self), DbError> {
        let q = "SELECT workflow_run_id,workflow_id,definition_version,definition_sha256,bot_id,status,step_count,completed_steps,current_step_index,state_seq,state_json,state_sha256,taint,authority_ceiling,policy_epoch,created_at,updated_at FROM workflow_runs WHERE workflow_run_id=?1 LIMIT 1";
        let Some(run) = c.query_row(q, [rid], row_to_workflow_run_json).optional()? else {
            return Err(nf("workflow_run_not_found", format!("Run {rid} not found")));
        };
        let rs = Self {
            run_id: rid.into(),
            bot_id: jstr(&run, "botId").into(),
            wf_id: jstr(&run, "workflowId").into(),
            count: run["stepCount"].as_i64().unwrap_or(1),
            comp: run["completedSteps"].as_u64().unwrap_or(0) as usize,
            cur: run["currentStepIndex"].as_u64().unwrap_or(0) as usize,
            seq: run["stateSeq"].as_i64().unwrap_or(0),
            state: serde_json::from_str(jstr(&run, "stateJson")).unwrap_or_default(),
            taint: run["taint"].as_i64().unwrap_or(0),
            ceil: run["authorityCeiling"].as_i64().unwrap_or(3),
            policy_epoch: run["policyEpoch"].as_i64().unwrap_or(1).max(1),
        };
        Ok((run, rs))
    }

    fn rec(
        &self,
        c: &Connection,
        idx: usize,
        k: &str,
        st: &str,
        out: &Value,
        tm: (i64, i64, i64),
    ) -> Result<(), DbError> {
        let os = serde_json::to_string(out)?;
        let (oh, r, i, (llm, s, e)) = (
            sha256_lower_hex(os.as_bytes()),
            &self.run_id,
            idx as i64,
            tm,
        );
        let att: i64 = c.query_row("SELECT COALESCE(MAX(attempt),0)+1 FROM workflow_step_executions WHERE workflow_run_id=?1 AND step_index=?2", params![r, i], |x| x.get(0))?;
        let iq = "INSERT INTO workflow_step_executions (workflow_run_id,step_index,attempt,kind,status,input_sha256,output_sha256,output_json,llm_calls,started_at,ended_at) VALUES (?1,?2,?3,?4,?5,?6,?7,?8,?9,?10,?11)";
        c.execute(iq, params![r, i, att, k, st, oh, oh, os, llm, s, e])?;
        Ok(())
    }

    fn save(
        &self,
        c: &Connection,
        st: &str,
        comp: usize,
        cur: usize,
        now: i64,
    ) -> Result<(), DbError> {
        let (s, (r, co, cu, sq)) = (
            serde_json::to_string(&self.state)?,
            (&self.run_id, comp as i64, cur as i64, self.seq),
        );
        let (sh, ta, ce) = (sha256_lower_hex(s.as_bytes()), self.taint, self.ceil);
        let q = "UPDATE workflow_runs SET status=?2,completed_steps=?3,current_step_index=?4,state_seq=state_seq+1,state_json=?5,state_sha256=?6,taint=MAX(taint,?7),authority_ceiling=CASE WHEN MAX(taint,?7)=1 THEN MIN(authority_ceiling,?8,1) ELSE MIN(authority_ceiling,?8) END,updated_at=?9 WHERE workflow_run_id=?1 AND state_seq=?10 AND status NOT IN ('SUCCEEDED','FAILED','CANCELLED')";
        if c.execute(q, params![r, st, co, cu, s, sh, ta, ce, now, sq])? != 1 {
            return Err(cf("workflow_state_conflict", format!("Run {r} conflicted")));
        }
        Ok(())
    }

    fn handoff(&self, c: &Connection, step: &Value, now: i64) -> Result<Value, DbError> {
        let (k, sn, ok) = (
            jstr(step, "kind"),
            jstr(step, "stepName"),
            step.get("outputKey").and_then(Value::as_str),
        );
        let (capped, _, _) = cap_value(Value::Object(self.state.clone()), MAX_HANDED_INPUT_BYTES);
        let mut goal = json!({ "stepIndex": self.cur, "stepName": sn, "kind": k, "outputKey": ok, "handedState": capped });
        for key in GOAL_KEYS {
            if let Some(v) = step.get(*key) {
                goal[*key] = v.clone();
            }
        }
        let (r, ci) = (&self.run_id, self.cur as i64);
        c.execute("UPDATE workflow_handoffs SET state='superseded',updated_at=?3 WHERE workflow_run_id=?1 AND step_index=?2 AND state IN ('queued','dispatched')", params![r, ci, now])?;
        let gn: i64 = c.query_row("SELECT COALESCE(MAX(generation),0)+1 FROM workflow_handoffs WHERE workflow_run_id=?1 AND step_index=?2", params![r, ci], |x| x.get(0))?;
        let (hid, sh) = (
            format!("hoff_{}", new_uuid()),
            sha256_lower_hex(format!("af_hoff_{}", new_uuid().replace('-', "")).as_bytes()),
        );
        let def_dl = match k {
            "ask_owner" => 1_800_000,
            "delegate_af" => 3_600_000,
            _ => 300_000,
        };
        let dl = now
            + step["deadlineMs"]
                .as_i64()
                .unwrap_or(def_dl)
                .clamp(1_000, 86_400_000);
        let gs = serde_json::to_string(&goal)?;
        let iq = "INSERT INTO workflow_handoffs (handoff_id,workflow_run_id,step_index,generation,kind,token_sha256,goal_json,deadline_at,state,escalation_card_id,result_json,created_at,updated_at) VALUES (?1,?2,?3,?4,?5,?6,?7,?8,'dispatched',NULL,NULL,?9,?9)";
        c.execute(iq, params![hid, r, ci, gn, k, sh, gs, dl, now])?;
        let out = json!({ "stepName": sn, "outputKey": ok, "handoffId": hid, "generation": gn });
        self.rec(c, self.cur, k, "waiting_handoff", &out, (0, now, now))?;
        Ok(json!({ "handoffId": hid, "generation": gn, "kind": k }))
    }
}

fn execute_steps(
    c: &Connection,
    dir: Option<&Path>,
    rid: &str,
    steps: &[Value],
    now: i64,
) -> Result<(Value, Option<Value>, Option<String>), DbError> {
    let max_t = (steps.len() * 4).max(4) as i64;
    loop {
        let (run, mut rs) = RunState::load(c, rid)?;
        if matches!(jstr(&run, "status"), "SUCCEEDED" | "FAILED" | "CANCELLED") {
            return Ok((run, None, None));
        }
        if rs.seq >= max_t || rs.cur >= steps.len() {
            let (st, code) = if rs.seq >= max_t {
                ("FAILED", Some("E_WORKFLOW_MAX_ITERATIONS".into()))
            } else if rs.comp == steps.len() {
                ("SUCCEEDED", None)
            } else {
                ("FAILED", Some("E_WORKFLOW_INCOMPLETE_STEPS".into()))
            };
            rs.save(c, st, rs.comp, rs.cur, now)?;
            return Ok((RunState::load(c, rid)?.0, None, code));
        }
        let step = &steps[rs.cur];
        let (kind, sname) = (jstr(step, "kind"), jstr(step, "stepName").to_string());
        let okey = step["outputKey"].as_str().map(str::to_string);
        if matches!(kind, "ai" | "review" | "ask_owner" | "delegate_af")
            && !(kind == "delegate_af" && (rs.taint == 1 || rs.ceil <= 1))
        {
            let pending = rs.handoff(c, step, now)?;
            rs.save(c, "WAITING_HANDOFF", rs.comp, rs.cur, now)?;
            return Ok((RunState::load(c, rid)?.0, Some(pending), None));
        }
        let (mut next_i, mut skip) = (rs.cur + 1, 0usize);
        let res: Result<Value, (String, &'static str)> = match kind {
            "delegate_af" => Err(("E_POLICY_ASK_CEILING".into(), "NEEDS_YOU")),
            "check" => {
                let ok = eval_pred(&rs.state, &step["predicate"]);
                if let Some(k) = &okey {
                    rs.state.insert(k.clone(), Value::Bool(ok));
                }
                if ok {
                    Ok(json!({ "passed": true }))
                } else {
                    Err(sf("E_WORKFLOW_CHECK_FAILED"))
                }
            }
            "decide_rule" => {
                let m = eval_pred(&rs.state, &step["predicate"]);
                let tgt = step[if m { "thenNextIndex" } else { "elseNextIndex" }]
                    .as_u64()
                    .unwrap_or(0) as usize;
                match () {
                    () if tgt <= rs.cur || tgt > steps.len() => {
                        Err(sf("E_WORKFLOW_STEP_OUT_OF_RANGE"))
                    }
                    () if steps[rs.cur + 1..tgt]
                        .iter()
                        .any(|s| jstr(s, "kind") == "check") =>
                    {
                        Err(sf("E_WORKFLOW_CANNOT_SKIP_CHECK"))
                    }
                    _ => {
                        skip = tgt - rs.cur - 1;
                        next_i = tgt;
                        Ok(json!({ "matched": m, "nextStepIndex": next_i, "skippedCount": skip }))
                    }
                }
            }
            "tabular_query" => match execute_tabular_query(step, &rs.state) {
                Ok((full, sum)) => {
                    if let Some(k) = &okey {
                        rs.state.insert(k.clone(), full);
                    }
                    Ok(sum)
                }
                Err(c) => Err(sf(c)),
            },
            "file" => exec_file_step(dir, step, &mut rs),
            "connector_read" => Err(sf("E_WF_CONNECTOR_CONTEXT_REQUIRED")),
            "code" if rs.taint == 1 || rs.ceil <= 1 => {
                Err(("E_POLICY_ASK_CEILING".into(), "NEEDS_YOU"))
            }
            "code" => Err(sf("E_WF_COMMAND_NOT_ALLOWED")),
            _ => Err(sf("E_WORKFLOW_STEP_INVALID")),
        };
        let mut out_v = match res {
            Ok(v) => v,
            Err((code, err_st)) => {
                rs.rec(
                    c,
                    rs.cur,
                    kind,
                    "failed",
                    &json!({ "stepName": sname, "errorCode": code }),
                    (0, now, now),
                )?;
                rs.save(c, err_st, rs.comp, rs.cur, now)?;
                return Ok((RunState::load(c, rid)?.0, None, Some(code)));
            }
        };
        if let Some(o) = out_v.as_object_mut() {
            o.insert("stepName".into(), json!(sname));
            if let Some(k) = &okey {
                o.insert("outputKey".into(), json!(k));
            }
        }
        if kind == "decide_rule" {
            for (si, sk) in steps.iter().enumerate().take(next_i).skip(rs.cur + 1) {
                rs.rec(
                    c,
                    si,
                    jstr(sk, "kind"),
                    "skipped",
                    &json!({ "stepName": jstr(sk, "stepName"), "skipped": true }),
                    (0, now, now),
                )?;
            }
        }
        let (nc, done) = (rs.comp + 1 + skip, next_i >= steps.len());
        let rst = if done && nc == steps.len() {
            "SUCCEEDED"
        } else if done {
            "FAILED"
        } else {
            "RUNNING"
        };
        rs.rec(c, rs.cur, kind, "succeeded", &out_v, (0, now, now))?;
        rs.save(c, rst, nc, next_i, now)?;
        if matches!(rst, "SUCCEEDED" | "FAILED") {
            return Ok((
                RunState::load(c, rid)?.0,
                None,
                (rst == "FAILED").then(|| "E_WORKFLOW_INCOMPLETE_STEPS".into()),
            ));
        }
    }
}

fn upsert_def_tx(
    conn: &Connection,
    bot_id: &str,
    wf_opt: Option<&str>,
    val: &Value,
    create: bool,
) -> Result<Value, DbError> {
    let obj = val.as_object().ok_or_else(|| bd("Body must be object"))?;
    let wf_id = match wf_opt {
        Some(id) => id.to_string(),
        None => match obj.get("workflowId").filter(|v| !v.is_null()) {
            Some(v) => valid_id(
                v.as_str().ok_or_else(|| bd("workflowId str"))?,
                "workflowId",
                128,
                false,
            )?,
            None => format!("wf_{}", &new_uuid().replace('-', "")[..12]),
        },
    };
    let now = now_millis();
    with_write_tx(conn, |tx| {
        let (bid, _) = bot_info(tx, bot_id)?;
        let mut d: Map<String, Value> = if create {
            if has_row(tx, "workflow_definitions", "workflow_id", &wf_id)? {
                return Err(cf(
                    "workflow_definition_exists",
                    format!("Workflow {wf_id} exists"),
                ));
            }
            serde_json::from_value(
                json!({ "workflowId": wf_id, "version": 0, "botId": bid, "name": "", "description": "", "enabled": false, "trigger": { "type": "manual" }, "skillIds": [], "steps": [] }),
            )?
        } else {
            serde_json::from_value(get_def_json(tx, &bid, &wf_id)?["definition"].clone())?
        };
        if let Some(n) = opt_str(obj.get("name"), "name", 160, false)? {
            d.insert("name".into(), Value::String(n));
        } else if create {
            return Err(bd("name required"));
        }
        if let Some(ds) = opt_str(obj.get("description"), "description", 1_024, true)? {
            d.insert("description".into(), Value::String(ds));
        }
        if let Some(v) = obj.get("enabled").filter(|v| !v.is_null()) {
            d.insert(
                "enabled".into(),
                Value::Bool(v.as_bool().ok_or_else(|| bd("enabled bool"))?),
            );
        }
        let en = i64::from(d["enabled"].as_bool().unwrap_or(false));
        if create || en == 1 {
            check_estop(tx)?;
        }
        let mut bump = false;
        if let Some(v) = obj.get("trigger").filter(|v| !v.is_null()) {
            d.insert("trigger".into(), valid_trigger(v)?);
            bump = true;
        }
        if let Some(v) = obj.get("skillIds").filter(|v| !v.is_null()) {
            let a = v.as_array().ok_or_else(|| bd("skillIds array"))?;
            if a.len() > MAX_WORKFLOW_SKILLS {
                return Err(bd("too many skills"));
            }
            let mut list = Vec::with_capacity(a.len());
            for x in a {
                list.push(Value::String(
                    opt_str(Some(x), "skillIds", 128, false)?.ok_or_else(|| bd("skill"))?,
                ));
            }
            d.insert("skillIds".into(), Value::Array(list));
            bump = true;
        }
        if let Some(v) = obj.get("steps").filter(|v| !v.is_null()) {
            d.insert(
                "steps".into(),
                Value::Array(validate_steps(
                    v.as_array().ok_or_else(|| bd("steps array"))?,
                )?),
            );
            bump = true;
        } else if create {
            return Err(bd("steps required"));
        } else {
            validate_steps(d["steps"].as_array().map(Vec::as_slice).unwrap_or(&[]))?;
        }
        let ver = if create {
            1
        } else {
            d["version"].as_i64().unwrap_or(1) + i64::from(bump)
        };
        d.insert("version".into(), json!(ver));
        let def_v = Value::Object(d);
        let (ds, ts, ks) = (
            serde_json::to_string(&def_v)?,
            serde_json::to_string(&def_v["trigger"])?,
            serde_json::to_string(&def_v["skillIds"])?,
        );
        let (sh, nm, dsc) = (
            sha256_lower_hex(ds.as_bytes()),
            jstr(&def_v, "name").to_string(),
            jstr(&def_v, "description").to_string(),
        );
        let q = if create {
            "INSERT INTO workflow_definitions (workflow_id,bot_id,version,definition_sha256,name,description,enabled,trigger_json,skill_ids_json,definition_json,created_at,updated_at) VALUES (?1,?2,?3,?4,?5,?6,?7,?8,?9,?10,?11,?11)"
        } else {
            "UPDATE workflow_definitions SET version=?3,definition_sha256=?4,name=?5,description=?6,enabled=?7,trigger_json=?8,skill_ids_json=?9,definition_json=?10,updated_at=?11 WHERE workflow_id=?1 AND bot_id=?2"
        };
        tx.execute(
            q,
            params![wf_id, bid, ver, sh, nm, dsc, en, ts, ks, ds, now],
        )?;
        personal::invalidate_definition(tx, &bid, &wf_id, Some(&sh))?;
        let ev_n = if create {
            "workflow.definition.created"
        } else {
            "workflow.definition.updated"
        };
        let ev =
            json!({ "workflowId": wf_id, "botId": bid, "version": ver, "definitionSha256": sh });
        append_event_on_conn(tx, None, ev_n, &ev)?;
        get_def_json(tx, &bid, &wf_id)
    })
}

impl DeskDb {
    pub fn list_bot_workflow_definitions(&self, bot_id: &str) -> Result<Vec<Value>, DbError> {
        self.with_conn(|c| {
            let (bid, _) = bot_info(c, bot_id)?;
            let mut s = c.prepare(&format!("SELECT {DEF_COLS} FROM workflow_definitions WHERE bot_id=?1 ORDER BY updated_at DESC,workflow_id ASC"))?;
            Ok(s.query_map([&bid], def_row_to_json)?.collect::<Result<Vec<_>, _>>()?)
        })
    }
    pub fn get_bot_workflow_definition(&self, bot_id: &str, wf_id: &str) -> Result<Value, DbError> {
        self.with_conn(|c| get_def_json(c, &bot_info(c, bot_id)?.0, wf_id))
    }
    pub fn create_bot_workflow_definition(
        &self,
        bot_id: &str,
        body: &Value,
    ) -> Result<Value, DbError> {
        self.with_conn(|c| upsert_def_tx(c, bot_id, None, body, true))
    }
    pub fn update_bot_workflow_definition(
        &self,
        bot_id: &str,
        wf_id: &str,
        patch: &Value,
    ) -> Result<Value, DbError> {
        self.with_conn(|c| upsert_def_tx(c, bot_id, Some(wf_id), patch, false))
    }

    pub fn delete_bot_workflow_definition(
        &self,
        bot_id: &str,
        wf_id: &str,
    ) -> Result<Value, DbError> {
        self.with_conn(|c| {
            with_write_tx(c, |tx| {
                let (bid, _) = bot_info(tx, bot_id)?;
                let n = tx.execute(
                    "DELETE FROM workflow_definitions WHERE workflow_id=?1 AND bot_id=?2",
                    params![wf_id, bid],
                )?;
                if n == 0 {
                    return Err(nf(
                        "workflow_not_found",
                        format!("Workflow {wf_id} not found"),
                    ));
                }
                personal::invalidate_definition(tx, &bid, wf_id, None)?;
                let ev = json!({ "workflowId": wf_id, "botId": bid });
                append_event_on_conn(tx, None, "workflow.definition.deleted", &ev)?;
                Ok(json!({ "ok": true, "workflowId": wf_id }))
            })
        })
    }

    pub fn dry_run_bot_workflow_definition(
        &self,
        bot_id: &str,
        wf_id: &str,
    ) -> Result<Value, DbError> {
        self.with_conn(|c| {
            let (bid, _) = bot_info(c, bot_id)?;
            let steps = get_def_json(c, &bid, wf_id)?["definition"]["steps"].as_array().cloned().unwrap_or_default();
            let (mut planned, mut approvals) = (Vec::with_capacity(steps.len()), Vec::new());
            for (idx, step) in steps.iter().enumerate() {
                let (k, req) = (jstr(step, "kind"), matches!(jstr(step, "kind"), "ask_owner" | "review" | "delegate_af"));
                let lbl = opt_str(step.get("approvalLabel"), "approvalLabel", 200, true).ok().flatten().filter(|s| !s.is_empty()).or_else(|| match k { "ask_owner" | "review" => Some("승인/거절 필요".into()), "delegate_af" => Some("코딩 작업 위임 (run.done 완료 검증)".into()), _ => None });
                let e = json!({ "stepIndex": idx, "stepName": jstr(step, "stepName"), "kind": k, "requiresApproval": req, "approvalLabel": lbl });
                if req { approvals.push(e.clone()); }
                planned.push(e);
            }
            Ok(json!({ "dryRun": true, "workflowId": wf_id, "botId": bid, "stepsPlanned": planned, "wouldRequireApproval": approvals }))
        })
    }

    pub fn start_bot_workflow_run(
        &self,
        bot_id: &str,
        wf_id: &str,
        body: &Value,
    ) -> Result<Value, DbError> {
        let obj = body.as_object().ok_or_else(|| br("Run payload object"))?;
        let init = match obj.get("initialState") {
            None | Some(Value::Null) => Map::new(),
            Some(Value::Object(m)) => m.clone(),
            _ => return Err(br("initialState object")),
        };
        let taint = obj
            .get("taint")
            .filter(|v| !v.is_null())
            .map(|v| {
                v.as_i64()
                    .filter(|n| matches!(n, 0 | 1))
                    .ok_or_else(|| br("taint 0|1"))
            })
            .transpose()?
            .unwrap_or(0);
        let req_c = obj
            .get("authorityCeiling")
            .filter(|v| !v.is_null())
            .map(|v| {
                v.as_i64()
                    .filter(|n| (0..=3).contains(n))
                    .ok_or_else(|| br("authorityCeiling"))
            })
            .transpose()?
            .unwrap_or(3);
        let ceil = if taint == 1 { req_c.min(1) } else { req_c };
        let rid = match obj.get("workflowRunId").filter(|v| !v.is_null()) {
            Some(v) => valid_id(
                v.as_str().ok_or_else(|| br("workflowRunId str"))?,
                "workflowRunId",
                128,
                true,
            )?,
            None => format!("wfr_{}", &new_uuid().replace('-', "")[..12]),
        };
        let dir = self.data_dir().map(Path::to_path_buf);
        self.with_conn(|c| with_write_tx(c, |tx| {
            let now = now_millis();
            check_estop(tx)?;
            let (bid, bot_ep) = bot_info(tx, bot_id)?;
            let ep = effective_policy_epoch(tx, bot_ep)?;
            let def = get_def_json(tx, &bid, wf_id)?;
            let steps = def["definition"]["steps"].as_array().cloned().unwrap_or_default();
            if steps.iter().any(|s|s["kind"]=="connector_read") {return Err(br("Use the authorized workflow read route")); }
            if steps.is_empty() { return Err(bd("workflow has no steps")); }
            if has_row(tx, "workflow_runs", "workflow_run_id", &rid)? { return Err(cf("workflow_run_exists", format!("Run {rid} exists"))); }
            let is = serde_json::to_string(&Value::Object(init))?;
            let (ver, sha, ish, sc) = (def["version"].as_i64().unwrap_or(1), jstr(&def, "definitionSha256"), sha256_lower_hex(is.as_bytes()), steps.len() as i64);
            let q = "INSERT INTO workflow_runs (workflow_run_id,workflow_id,definition_version,definition_sha256,bot_id,status,step_count,completed_steps,current_step_index,state_seq,state_json,state_sha256,taint,authority_ceiling,policy_epoch,created_at,updated_at) VALUES (?1,?2,?3,?4,?5,'PENDING',?6,0,0,0,?7,?8,?9,?10,?11,?12,?12)";
            tx.execute(q, params![rid, wf_id, ver, sha, bid, sc, is, ish, taint, ceil, ep, now])?;
            let (rj, pending, fail_code) = execute_steps(tx, dir.as_deref(), &rid, &steps, now)?;
            let llm: i64 = tx.query_row("SELECT COALESCE(SUM(llm_calls),0) FROM workflow_step_executions WHERE workflow_run_id=?1", [&rid], |r| r.get(0))?;
            let ev = json!({ "workflowRunId": rid, "botId": bid, "workflowId": wf_id, "status": rj["status"] });
            append_event_on_conn(tx, None, "workflow.run.created", &ev)?;
            let mut outcome = json!({ "run": rj, "totalLlmCalls": llm });
            if let Some(h) = pending { outcome["pendingHandoff"] = h; }
            if let Some(c) = fail_code { outcome["failureCode"] = Value::String(c); }
            Ok(json!({ "workflowRun": rj, "outcome": outcome }))
        }))
    }

    pub fn complete_workflow_handoff_and_advance(
        &self,
        run_id: &str,
        handoff_id: &str,
        output: &Value,
    ) -> Result<Value, DbError> {
        let dir = self.data_dir().map(Path::to_path_buf);
        self.complete_workflow_handoff_with_now(
            run_id,
            handoff_id,
            output,
            dir.as_deref(),
            now_millis,
        )
    }

    fn complete_workflow_handoff_with_now<F: Fn() -> i64>(
        &self,
        run_id: &str,
        handoff_id: &str,
        output: &Value,
        dir: Option<&Path>,
        now_fn: F,
    ) -> Result<Value, DbError> {
        let Some(approved) = output.get("approved").and_then(Value::as_bool) else {
            return Err(DbError::InvalidInput {
                code: "invalid_workflow_handoff",
                message: "Field `approved` (boolean) is required".into(),
            });
        };
        let expected_gen = match output.get("generation") {
            None | Some(Value::Null) => None,
            Some(v) => {
                Some(
                    v.as_i64()
                        .filter(|&g| g >= 1)
                        .ok_or_else(|| DbError::InvalidInput {
                            code: "invalid_workflow_handoff",
                            message: "Field `generation` must be a positive integer".into(),
                        })?,
                )
            }
        };
        let decision = af_protocol::policy::step_approval_decision(approved);
        let (capped, _, _) = cap_value(output.clone(), MAX_HANDED_INPUT_BYTES);
        let os = serde_json::to_string(&capped)?;
        self.with_conn(|c| with_write_tx(c, |tx| {
            let now = now_fn();
            check_estop(tx)?;
            let q = "SELECT state,step_index,generation,kind,deadline_at,created_at FROM workflow_handoffs WHERE handoff_id=?1 AND workflow_run_id=?2 LIMIT 1";
            let row: Option<(String, i64, i64, String, i64, i64)> = tx
                .query_row(q, params![handoff_id, run_id], |r| {
                    Ok((
                        r.get(0)?,
                        r.get(1)?,
                        r.get(2)?,
                        r.get(3)?,
                        r.get(4)?,
                        r.get(5)?,
                    ))
                })
                .optional()?;
            let Some((h_st, s_idx, gen_n, kind, deadline_at, h_cr)) = row else {
                return Err(nf(
                    "handoff_not_found",
                    format!("Handoff {handoff_id} not found"),
                ));
            };
            let (run, mut rs) = RunState::load(tx, run_id)?;
            let run_status = jstr(&run, "status");
            if matches!(run_status, "SUCCEEDED" | "FAILED" | "CANCELLED") {
                return Err(cf(
                    "workflow_run_terminal",
                    format!("Run {run_id} terminal"),
                ));
            }
            if !matches!(run_status, "WAITING_HANDOFF" | "RUNNING") {
                return Err(cf(
                    "workflow_run_not_waiting_handoff",
                    format!("Run {run_id} is {run_status}"),
                ));
            }
            match h_st.as_str() {
                "queued" | "dispatched" => {}
                "superseded" => {
                    return Err(cf(
                        "handoff_stale_generation",
                        format!("Handoff {handoff_id} is superseded"),
                    ));
                }
                "expired" => {
                    return Err(cf(
                        "handoff_expired",
                        format!("Handoff {handoff_id} is expired"),
                    ));
                }
                _ => {
                    return Err(cf(
                        "handoff_already_completed",
                        format!("Handoff {handoff_id} is {h_st}"),
                    ));
                }
            }
            if deadline_at <= now {
                return Err(cf(
                    "handoff_expired",
                    format!("Handoff {handoff_id} expired"),
                ));
            }
            if usize::try_from(s_idx).ok() != Some(rs.cur) {
                return Err(cf(
                    "handoff_stale_step",
                    format!(
                        "Handoff {handoff_id} step {s_idx} does not match current step {}",
                        rs.cur
                    ),
                ));
            }
            let latest_gen: i64 = tx.query_row(
                "SELECT COALESCE(MAX(generation),0) FROM workflow_handoffs WHERE workflow_run_id=?1 AND step_index=?2",
                params![run_id, s_idx],
                |r| r.get(0),
            )?;
            if gen_n < latest_gen {
                return Err(cf(
                    "handoff_stale_generation",
                    format!(
                        "Handoff {handoff_id} generation {gen_n} is behind latest generation {latest_gen}"
                    ),
                ));
            }
            if let Some(exp_gen) = expected_gen
                && exp_gen != gen_n
            {
                return Err(cf(
                    "handoff_stale_generation",
                    format!(
                        "Expected generation {exp_gen} does not match handoff generation {gen_n}"
                    ),
                ));
            }
            let bot = get_bot_on_conn(tx, &rs.bot_id)?;
            let bot_state = jstr(&bot, "state");
            if bot_state == "estopped" {
                return Err(DbError::Forbidden {
                    code: "estop_active",
                    message: "Bot is estopped".into(),
                });
            }
            if bot_state == "archived" {
                return Err(cf("bot_archived", format!("Bot {} is archived", rs.bot_id)));
            }
            if bot_state.eq_ignore_ascii_case("paused") {
                return Err(cf("scope_paused", format!("Bot {} is paused", rs.bot_id)));
            }
            let bot_epoch = bot["policyEpoch"].as_i64().unwrap_or(1).max(1);
            let current_epoch = effective_policy_epoch(tx, bot_epoch)?;
            if current_epoch != rs.policy_epoch {
                return Err(cf(
                    "stale_policy_epoch",
                    format!(
                        "Run {run_id} policy epoch {} does not match effective policy epoch {current_epoch}",
                        rs.policy_epoch
                    ),
                ));
            }
            let uq = "UPDATE workflow_handoffs SET state='consumed',result_json=?3,updated_at=?4 WHERE handoff_id=?1 AND workflow_run_id=?2 AND step_index=?5 AND generation=?6 AND deadline_at>?4 AND state IN ('queued','dispatched')";
            let updated = tx.execute(uq, params![handoff_id, run_id, os, now, s_idx, gen_n])?;
            if updated != 1 {
                return Err(cf(
                    "handoff_already_completed",
                    format!("Handoff {handoff_id} already consumed"),
                ));
            }
            rs.state.insert("lastHandoffOutput".into(), capped.clone());
            let steps_opt = get_definition_steps_on_conn(tx, &rs.wf_id)?;
            let step_idx = rs.cur;
            if !decision.advances() {
                tx.execute(
                    "UPDATE workflow_handoffs SET state='superseded',updated_at=?2 WHERE workflow_run_id=?1 AND state IN ('queued','dispatched')",
                    params![run_id, now],
                )?;
                let sname = steps_opt
                    .as_deref()
                    .and_then(|steps| steps.get(step_idx))
                    .map(|s| jstr(s, "stepName"))
                    .unwrap_or("");
                let okey = steps_opt
                    .as_deref()
                    .and_then(|steps| steps.get(step_idx))
                    .and_then(|s| s["outputKey"].as_str())
                    .map(str::to_string);
                if let Some(ok) = &okey {
                    rs.state.insert(ok.clone(), capped.clone());
                }
                let out = json!({ "stepName": sname, "outputKey": okey, "approved": false, "result": capped });
                rs.rec(tx, step_idx, &kind, decision.step_status(), &out, (0, h_cr, now))?;
                rs.save(tx, "CANCELLED", rs.comp, rs.cur, now)?;
            } else if let Some(steps) = steps_opt {
                tx.execute(
                    "UPDATE workflow_handoffs SET state='superseded',updated_at=?3 WHERE workflow_run_id=?1 AND step_index=?2 AND state IN ('queued','dispatched')",
                    params![run_id, s_idx, now],
                )?;
                let sname = steps.get(rs.cur).map(|s| jstr(s, "stepName")).unwrap_or("");
                let okey = steps.get(rs.cur).and_then(|s| s["outputKey"].as_str()).map(str::to_string);
                if let Some(ok) = &okey { rs.state.insert(ok.clone(), capped.clone()); }
                let out = json!({ "stepName": sname, "outputKey": okey, "result": capped });
                rs.rec(tx, rs.cur, &kind, decision.step_status(), &out, (i64::from(matches!(kind.as_str(), "ai" | "review")), h_cr, now))?;
                let (ni, nc) = (rs.cur + 1, (rs.comp + 1).min(steps.len()));
                let done = ni >= steps.len() && nc == steps.len();
                rs.save(tx, if done { "SUCCEEDED" } else { "RUNNING" }, nc, ni, now)?;
                if !done {
                    execute_steps(tx, dir, run_id, &steps, now)?;
                }
            } else {
                tx.execute(
                    "UPDATE workflow_handoffs SET state='superseded',updated_at=?3 WHERE workflow_run_id=?1 AND step_index=?2 AND state IN ('queued','dispatched')",
                    params![run_id, s_idx, now],
                )?;
                let ms = rs.count.max(1) as usize;
                let nc = (rs.comp + 1).min(ms);
                rs.save(tx, if nc >= ms { "SUCCEEDED" } else { "RUNNING" }, nc, (rs.cur + 1).min(ms), now)?;
            }
            let ev = json!({
                "workflowRunId": run_id,
                "handoffId": handoff_id,
                "stepIndex": s_idx,
                "generation": gen_n,
                "kind": kind,
                "approved": approved,
                "stepStatus": decision.step_status(),
            });
            append_event_on_conn(tx, None, "workflow.handoff.completed", &ev)?;
            Ok(())
        }))?;
        self.list_workflow_steps(run_id)
    }
}

#[cfg(all(test, unix))]
mod exec_file_step_tests {
    use std::os::unix::fs::symlink;

    use super::*;

    fn test_run_state(bot_id: &str) -> RunState {
        let mut state = Map::new();
        state.insert("body".into(), Value::String("payload".into()));
        RunState {
            run_id: "wfr_test".into(),
            bot_id: bot_id.into(),
            wf_id: "wf_test".into(),
            count: 1,
            comp: 0,
            cur: 0,
            seq: 0,
            state,
            taint: 0,
            ceil: 3,
            policy_epoch: 1,
        }
    }

    #[test]
    fn exec_file_step_blocks_nested_symlinks_into_git_and_login_dirs() {
        let root = std::env::temp_dir().join(format!("af-db-p8-file-step-{}", new_uuid()));
        let data_dir = root.join("data");
        let bot_id = "bot-p8";
        let workspace = data_dir.join("bots").join(bot_id).join("workspace");
        let fake_git = root.join("repo").join(".git");
        let fake_home = root.join("home");
        let fake_claude = fake_home.join(".claude");
        fs::create_dir_all(&workspace).expect("workspace");
        fs::create_dir_all(&fake_git).expect("fake git");
        fs::create_dir_all(&fake_claude).expect("fake claude");

        symlink(&fake_git, workspace.join("gl")).expect("symlink gl");
        symlink(&fake_claude, workspace.join("cl")).expect("symlink cl");
        symlink(workspace.join("hop2"), workspace.join("hop1")).expect("symlink hop1");
        symlink(fake_git.join("future"), workspace.join("hop2")).expect("symlink hop2");

        for rel in ["gl/newdir/payload", "cl/settings.json", "hop1/sub/payload"] {
            let mut rs = test_run_state(bot_id);
            let step = json!({
                "mode": "write",
                "relPath": rel,
                "contentFromStateKey": "body",
                "outputKey": "out"
            });
            let err = exec_file_step_with_home(Some(&data_dir), fake_home.to_str(), &step, &mut rs)
                .expect_err(&format!("expected E_WF_UNSAFE_PATH for {rel}"));
            assert_eq!(err.0, "E_WF_UNSAFE_PATH", "rel={rel}");
        }
        assert!(!fake_git.join("newdir").exists());
        assert!(!fake_claude.join("settings.json").exists());
        assert!(!fake_git.join("future").exists());

        let in_ws_home = workspace.join("subhome");
        let in_ws_claude = in_ws_home.join(".claude");
        fs::create_dir_all(&in_ws_claude).expect("in_ws_claude");
        symlink(&in_ws_claude, workspace.join("cl_in_ws")).expect("symlink cl_in_ws");
        let mut rs_in_ws = test_run_state(bot_id);
        let in_ws_step = json!({
            "mode": "write",
            "relPath": "cl_in_ws/settings.json",
            "contentFromStateKey": "body",
            "outputKey": "out"
        });
        let err_in_ws = exec_file_step_with_home(
            Some(&data_dir),
            in_ws_home.to_str(),
            &in_ws_step,
            &mut rs_in_ws,
        )
        .expect_err("expected E_WF_UNSAFE_PATH for in-workspace login dir");
        assert_eq!(err_in_ws.0, "E_WF_UNSAFE_PATH");
        assert!(!in_ws_claude.join("settings.json").exists());

        let mut rs = test_run_state(bot_id);
        let ok_step = json!({
            "mode": "write",
            "relPath": "notes/ok.txt",
            "contentFromStateKey": "body",
            "outputKey": "out"
        });
        exec_file_step_with_home(Some(&data_dir), fake_home.to_str(), &ok_step, &mut rs)
            .expect("normal workspace write should succeed");
        assert_eq!(
            fs::read_to_string(workspace.join("notes/ok.txt")).expect("read ok"),
            "payload"
        );
        let _ = fs::remove_dir_all(&root);
    }
}

#[cfg(test)]
mod handoff_guard_tests {
    use super::*;

    fn open_test_db(label: &str) -> (PathBuf, DeskDb) {
        let root = std::env::temp_dir().join(format!("af-db-wf-c14-{label}-{}", new_uuid()));
        let data_dir = root.join("data");
        fs::create_dir_all(&data_dir).expect("mkdir data");
        let db = DeskDb::open(
            &data_dir.join("agentflow.db"),
            Some(&crate::test_support::migrations_dir()),
        )
        .expect("open db");
        (root, db)
    }

    fn seed_bot_and_workflow(db: &DeskDb, bot_id: &str, wf_id: &str, rel_path: &str) {
        db.create_bot(&json!({
            "botId": bot_id,
            "slug": bot_id,
            "displayName": "C14 Bot",
            "agentHarness": "claude"
        }))
        .expect("create bot");
        db.create_bot_workflow_definition(
            bot_id,
            &json!({
                "workflowId": wf_id,
                "name": "C14 Guard Workflow",
                "enabled": true,
                "steps": [
                    {
                        "stepName": "gate-1",
                        "kind": "ask_owner",
                        "question": "Approve gate 1?",
                        "outputKey": "d1"
                    },
                    {
                        "stepName": "write-effect",
                        "kind": "file",
                        "mode": "write",
                        "relPath": rel_path,
                        "contentFromStateKey": "payload",
                        "outputKey": "wrote"
                    },
                    {
                        "stepName": "gate-2",
                        "kind": "ask_owner",
                        "question": "Approve gate 2?",
                        "outputKey": "d2"
                    }
                ]
            }),
        )
        .expect("create workflow");
    }

    #[test]
    fn reject_blocks_late_approval_across_reopen_and_supersedes_siblings() {
        let (root, db) = open_test_db("reject-reopen");
        let db_path = root.join("data").join("agentflow.db");
        let effect_file = root
            .join("data")
            .join("bots")
            .join("c14-bot")
            .join("workspace")
            .join("out.txt");
        seed_bot_and_workflow(&db, "c14-bot", "c14-wf", "out.txt");

        let started = db
            .start_bot_workflow_run(
                "c14-bot",
                "c14-wf",
                &json!({
                    "workflowRunId": "c14-run-reject",
                    "initialState": { "payload": "SHOULD_NOT_WRITE" }
                }),
            )
            .expect("start run");
        let hid1 = started["outcome"]["pendingHandoff"]["handoffId"]
            .as_str()
            .expect("hid1")
            .to_string();

        let now = now_millis();
        db.with_conn(|c| {
            c.execute(
                "INSERT INTO workflow_handoffs (handoff_id,workflow_run_id,step_index,generation,kind,token_sha256,goal_json,deadline_at,state,escalation_card_id,result_json,created_at,updated_at) VALUES ('hoff_sibling','c14-run-reject',2,1,'ask_owner',?1,'{}',?2,'dispatched',NULL,NULL,?3,?3)",
                params![sha256_lower_hex(b"sib"), now + 60_000, now],
            )?;
            Ok(())
        })
        .expect("insert sibling handoff");

        let rejected = db
            .complete_workflow_handoff_and_advance(
                "c14-run-reject",
                &hid1,
                &json!({ "approved": false }),
            )
            .expect("reject");
        assert_eq!(rejected["workflowRun"]["status"], "CANCELLED");
        assert_eq!(rejected["workflowRun"]["completedSteps"], 0);
        let seq_after_reject = rejected["workflowRun"]["stateSeq"].as_i64().expect("seq");
        assert!(!effect_file.exists());
        let sib_state: String = db
            .with_conn(|c| {
                Ok(c.query_row(
                    "SELECT state FROM workflow_handoffs WHERE handoff_id='hoff_sibling'",
                    [],
                    |r| r.get(0),
                )?)
            })
            .expect("sibling state");
        assert_eq!(sib_state, "superseded");

        drop(db);
        let reopened = DeskDb::open(&db_path, Some(&crate::test_support::migrations_dir()))
            .expect("reopen db");
        let err = reopened
            .complete_workflow_handoff_and_advance(
                "c14-run-reject",
                &hid1,
                &json!({ "approved": true }),
            )
            .expect_err("late approval after reopen must fail");
        assert!(
            matches!(
                err,
                DbError::Conflict {
                    code: "workflow_run_terminal",
                    ..
                }
            ),
            "unexpected err: {err:?}"
        );
        let after = reopened
            .list_workflow_steps("c14-run-reject")
            .expect("list steps");
        assert_eq!(after["workflowRun"]["status"], "CANCELLED");
        assert_eq!(after["workflowRun"]["stateSeq"], seq_after_reject);
        assert!(
            !after["steps"]
                .as_array()
                .expect("steps")
                .iter()
                .any(|s| s["stepIndex"] == 1 || (s["stepIndex"] == 0 && s["status"] == "succeeded"))
        );
        assert!(!effect_file.exists());
        let _ = fs::remove_dir_all(&root);
    }

    #[test]
    fn previous_generation_and_stale_step_blocked_only_current_generation_advances() {
        let (root, db) = open_test_db("gen-guard");
        let effect_file = root
            .join("data")
            .join("bots")
            .join("c14-gen-bot")
            .join("workspace")
            .join("gen.txt");
        seed_bot_and_workflow(&db, "c14-gen-bot", "c14-gen-wf", "gen.txt");

        let started = db
            .start_bot_workflow_run(
                "c14-gen-bot",
                "c14-gen-wf",
                &json!({
                    "workflowRunId": "c14-run-gen",
                    "initialState": { "payload": "CURRENT_GEN_OK" }
                }),
            )
            .expect("start run");
        let hid_gen1 = started["outcome"]["pendingHandoff"]["handoffId"]
            .as_str()
            .expect("hid_gen1")
            .to_string();

        let now = now_millis();
        let hid_gen2 = "hoff_gen2".to_string();
        db.with_conn(|c| {
            c.execute(
                "INSERT INTO workflow_handoffs (handoff_id,workflow_run_id,step_index,generation,kind,token_sha256,goal_json,deadline_at,state,escalation_card_id,result_json,created_at,updated_at) VALUES (?1,'c14-run-gen',0,2,'ask_owner',?2,'{}',?3,'dispatched',NULL,NULL,?4,?4)",
                params![hid_gen2, sha256_lower_hex(b"gen2"), now + 60_000, now],
            )?;
            Ok(())
        })
        .expect("insert gen2 without superseding gen1");

        let err_old = db
            .complete_workflow_handoff_and_advance(
                "c14-run-gen",
                &hid_gen1,
                &json!({ "approved": true }),
            )
            .expect_err("previous generation must be blocked");
        assert!(
            matches!(
                err_old,
                DbError::Conflict {
                    code: "handoff_stale_generation",
                    ..
                }
            ),
            "unexpected err: {err_old:?}"
        );
        assert!(!effect_file.exists());

        let err_mismatch = db
            .complete_workflow_handoff_and_advance(
                "c14-run-gen",
                &hid_gen2,
                &json!({ "approved": true, "generation": 1 }),
            )
            .expect_err("mismatched generation must be blocked");
        assert!(
            matches!(
                err_mismatch,
                DbError::Conflict {
                    code: "handoff_stale_generation",
                    ..
                }
            ),
            "unexpected err: {err_mismatch:?}"
        );
        assert!(!effect_file.exists());

        let advanced = db
            .complete_workflow_handoff_and_advance(
                "c14-run-gen",
                &hid_gen2,
                &json!({ "approved": true, "generation": 2 }),
            )
            .expect("current generation must advance");
        assert_eq!(advanced["workflowRun"]["status"], "WAITING_HANDOFF");
        assert_eq!(advanced["workflowRun"]["currentStepIndex"], 2);
        assert_eq!(advanced["workflowRun"]["completedSteps"], 2);
        assert_eq!(
            fs::read_to_string(&effect_file).expect("read effect"),
            "CURRENT_GEN_OK"
        );

        let err_replay = db
            .complete_workflow_handoff_and_advance(
                "c14-run-gen",
                &hid_gen2,
                &json!({ "approved": true, "generation": 2 }),
            )
            .expect_err("replay of consumed handoff must fail");
        assert!(
            matches!(
                err_replay,
                DbError::Conflict {
                    code: "handoff_already_completed",
                    ..
                }
            ),
            "unexpected err: {err_replay:?}"
        );

        db.with_conn(|c| {
            c.execute(
                "INSERT INTO workflow_handoffs (handoff_id,workflow_run_id,step_index,generation,kind,token_sha256,goal_json,deadline_at,state,escalation_card_id,result_json,created_at,updated_at) VALUES ('hoff_stale_step','c14-run-gen',0,3,'ask_owner',?1,'{}',?2,'dispatched',NULL,NULL,?3,?3)",
                params![sha256_lower_hex(b"stale_step"), now + 60_000, now],
            )?;
            Ok(())
        })
        .expect("insert stale step handoff");
        let err_step = db
            .complete_workflow_handoff_and_advance(
                "c14-run-gen",
                "hoff_stale_step",
                &json!({ "approved": true }),
            )
            .expect_err("stale step handoff must fail");
        assert!(
            matches!(
                err_step,
                DbError::Conflict {
                    code: "handoff_stale_step",
                    ..
                }
            ),
            "unexpected err: {err_step:?}"
        );
        let _ = fs::remove_dir_all(&root);
    }

    #[test]
    fn expired_needs_you_and_revoked_policy_epoch_blocked_with_zero_side_effects() {
        let (root, db) = open_test_db("revoked-expired");
        let effect_file = root
            .join("data")
            .join("bots")
            .join("c14-sec-bot")
            .join("workspace")
            .join("sec.txt");
        seed_bot_and_workflow(&db, "c14-sec-bot", "c14-sec-wf", "sec.txt");

        let s_exp = db
            .start_bot_workflow_run(
                "c14-sec-bot",
                "c14-sec-wf",
                &json!({ "workflowRunId": "c14-exp", "initialState": { "payload": "NO" } }),
            )
            .expect("start exp");
        let hid_exp = s_exp["outcome"]["pendingHandoff"]["handoffId"]
            .as_str()
            .expect("hid_exp")
            .to_string();
        db.with_conn(|c| {
            c.execute(
                "UPDATE workflow_handoffs SET deadline_at=1 WHERE handoff_id=?1",
                [&hid_exp],
            )?;
            Ok(())
        })
        .expect("expire handoff");
        let err_exp = db
            .complete_workflow_handoff_and_advance(
                "c14-exp",
                &hid_exp,
                &json!({ "approved": true }),
            )
            .expect_err("expired handoff must fail");
        assert!(
            matches!(
                err_exp,
                DbError::Conflict {
                    code: "handoff_expired",
                    ..
                }
            ),
            "unexpected err: {err_exp:?}"
        );
        assert!(!effect_file.exists());

        let s_ny = db
            .start_bot_workflow_run(
                "c14-sec-bot",
                "c14-sec-wf",
                &json!({ "workflowRunId": "c14-ny", "initialState": { "payload": "NO" } }),
            )
            .expect("start ny");
        let hid_ny = s_ny["outcome"]["pendingHandoff"]["handoffId"]
            .as_str()
            .expect("hid_ny")
            .to_string();
        db.with_conn(|c| {
            c.execute(
                "UPDATE workflow_runs SET status='NEEDS_YOU' WHERE workflow_run_id='c14-ny'",
                [],
            )?;
            Ok(())
        })
        .expect("set NEEDS_YOU");
        let err_ny = db
            .complete_workflow_handoff_and_advance("c14-ny", &hid_ny, &json!({ "approved": true }))
            .expect_err("NEEDS_YOU run must fail");
        assert!(
            matches!(
                err_ny,
                DbError::Conflict {
                    code: "workflow_run_not_waiting_handoff",
                    ..
                }
            ),
            "unexpected err: {err_ny:?}"
        );
        assert!(!effect_file.exists());

        let s_ep = db
            .start_bot_workflow_run(
                "c14-sec-bot",
                "c14-sec-wf",
                &json!({ "workflowRunId": "c14-ep", "initialState": { "payload": "NO" } }),
            )
            .expect("start ep");
        let hid_ep = s_ep["outcome"]["pendingHandoff"]["handoffId"]
            .as_str()
            .expect("hid_ep")
            .to_string();
        db.with_conn(|c| {
            c.execute(
                "UPDATE bots SET policy_epoch=policy_epoch+1 WHERE bot_id='c14-sec-bot'",
                [],
            )?;
            Ok(())
        })
        .expect("bump policy_epoch");
        let err_ep = db
            .complete_workflow_handoff_and_advance("c14-ep", &hid_ep, &json!({ "approved": true }))
            .expect_err("stale policy_epoch must fail");
        assert!(
            matches!(
                err_ep,
                DbError::Conflict {
                    code: "stale_policy_epoch",
                    ..
                }
            ),
            "unexpected err: {err_ep:?}"
        );
        assert!(!effect_file.exists());
        let _ = fs::remove_dir_all(&root);
    }

    #[test]
    fn global_estop_toggle_invalidates_pre_estop_handoff_even_when_bot_epoch_exceeds_estop_epoch() {
        let (root, db) = open_test_db("estop-epoch");
        let effect_file = root
            .join("data")
            .join("bots")
            .join("c14-estop-bot")
            .join("workspace")
            .join("estop.txt");
        seed_bot_and_workflow(&db, "c14-estop-bot", "c14-estop-wf", "estop.txt");

        db.with_conn(|c| {
            c.execute(
                "UPDATE bots SET policy_epoch=4 WHERE bot_id='c14-estop-bot'",
                [],
            )?;
            Ok(())
        })
        .expect("set bot policy_epoch=4");

        let started = db
            .start_bot_workflow_run(
                "c14-estop-bot",
                "c14-estop-wf",
                &json!({
                    "workflowRunId": "c14-pre-estop",
                    "initialState": { "payload": "MUST_NOT_WRITE" }
                }),
            )
            .expect("start pre-estop run");
        assert_eq!(started["workflowRun"]["policyEpoch"], 4);
        let hid_pre = started["outcome"]["pendingHandoff"]["handoffId"]
            .as_str()
            .expect("hid_pre")
            .to_string();

        db.set_estop(true).expect("estop on");
        db.set_estop(false).expect("estop off");
        assert_eq!(db.get_estop_epoch().expect("estop epoch"), 2);

        let err_pre = db
            .complete_workflow_handoff_and_advance(
                "c14-pre-estop",
                &hid_pre,
                &json!({ "approved": true }),
            )
            .expect_err("pre-estop handoff must fail after estop on->off");
        assert!(
            matches!(
                err_pre,
                DbError::Conflict {
                    code: "stale_policy_epoch",
                    ..
                }
            ),
            "unexpected err: {err_pre:?}"
        );
        assert!(!effect_file.exists());

        let post = db
            .start_bot_workflow_run(
                "c14-estop-bot",
                "c14-estop-wf",
                &json!({
                    "workflowRunId": "c14-post-estop",
                    "initialState": { "payload": "POST_ESTOP_OK" }
                }),
            )
            .expect("start post-estop run");
        assert_eq!(post["workflowRun"]["policyEpoch"], 6);
        let hid_post = post["outcome"]["pendingHandoff"]["handoffId"]
            .as_str()
            .expect("hid_post")
            .to_string();
        let done = db
            .complete_workflow_handoff_and_advance(
                "c14-post-estop",
                &hid_post,
                &json!({ "approved": true }),
            )
            .expect("post-estop run must succeed");
        assert_eq!(done["workflowRun"]["status"], "WAITING_HANDOFF");
        assert_eq!(done["workflowRun"]["currentStepIndex"], 2);
        assert_eq!(
            fs::read_to_string(&effect_file).expect("read effect"),
            "POST_ESTOP_OK"
        );
        let _ = fs::remove_dir_all(&root);
    }

    #[test]
    fn deadline_boundaries_and_paused_bot_toctou_guard_block_with_zero_side_effects() {
        let (root, db) = open_test_db("deadline-paused");
        let effect_file = root
            .join("data")
            .join("bots")
            .join("c14-bnd-bot")
            .join("workspace")
            .join("bnd.txt");
        seed_bot_and_workflow(&db, "c14-bnd-bot", "c14-bnd-wf", "bnd.txt");

        let s_zero = db
            .start_bot_workflow_run(
                "c14-bnd-bot",
                "c14-bnd-wf",
                &json!({ "workflowRunId": "c14-dl-zero", "initialState": { "payload": "NO" } }),
            )
            .expect("start zero");
        let hid_zero = s_zero["outcome"]["pendingHandoff"]["handoffId"]
            .as_str()
            .expect("hid_zero")
            .to_string();
        for bad_dl in [0i64, -10i64] {
            db.with_conn(|c| {
                c.execute(
                    "UPDATE workflow_handoffs SET deadline_at=?1 WHERE handoff_id=?2",
                    params![bad_dl, hid_zero],
                )?;
                Ok(())
            })
            .expect("set bad deadline");
            let err = db
                .complete_workflow_handoff_and_advance(
                    "c14-dl-zero",
                    &hid_zero,
                    &json!({ "approved": true }),
                )
                .expect_err("non-positive deadline must expire");
            assert!(
                matches!(
                    err,
                    DbError::Conflict {
                        code: "handoff_expired",
                        ..
                    }
                ),
                "bad_dl={bad_dl} err={err:?}"
            );
        }
        assert!(!effect_file.exists());

        let exact_dl = 5_000_000_000_000i64;
        db.with_conn(|c| {
            c.execute(
                "UPDATE workflow_handoffs SET deadline_at=?1 WHERE handoff_id=?2",
                params![exact_dl, hid_zero],
            )?;
            Ok(())
        })
        .expect("set exact deadline");
        let dir = db.data_dir().map(Path::to_path_buf);
        let err_eq = db
            .complete_workflow_handoff_with_now(
                "c14-dl-zero",
                &hid_zero,
                &json!({ "approved": true }),
                dir.as_deref(),
                || exact_dl,
            )
            .expect_err("deadline_at == now must expire");
        assert!(
            matches!(
                err_eq,
                DbError::Conflict {
                    code: "handoff_expired",
                    ..
                }
            ),
            "unexpected err: {err_eq:?}"
        );
        assert!(!effect_file.exists());

        let s_paused = db
            .start_bot_workflow_run(
                "c14-bnd-bot",
                "c14-bnd-wf",
                &json!({ "workflowRunId": "c14-paused", "initialState": { "payload": "NO" } }),
            )
            .expect("start paused");
        let hid_paused = s_paused["outcome"]["pendingHandoff"]["handoffId"]
            .as_str()
            .expect("hid_paused")
            .to_string();
        db.with_conn(|c| {
            c.execute(
                "UPDATE bots SET state='paused' WHERE bot_id='c14-bnd-bot'",
                [],
            )?;
            Ok(())
        })
        .expect("pause bot without epoch bump");
        let err_paused = db
            .complete_workflow_handoff_and_advance(
                "c14-paused",
                &hid_paused,
                &json!({ "approved": true }),
            )
            .expect_err("paused bot must fail inside write tx");
        assert!(
            matches!(
                err_paused,
                DbError::Conflict {
                    code: "scope_paused",
                    ..
                }
            ),
            "unexpected err: {err_paused:?}"
        );
        assert!(!effect_file.exists());
        let _ = fs::remove_dir_all(&root);
    }
}
