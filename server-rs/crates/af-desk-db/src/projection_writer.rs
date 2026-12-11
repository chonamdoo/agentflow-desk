use std::collections::{HashMap, HashSet};
use std::fs::{self, File};
use std::io::Read;
use std::path::{Path, PathBuf};

use rusqlite::{Connection, OptionalExtension, params};
use serde_json::{Map, Value, json};

use crate::migrate::DbError;

const SQLITE_HEADER: &[u8; 16] = b"SQLite format 3\0";
const BOARD_SCHEMA_V1: &str = "af-board/1";
const PROJECT_BOARD_PREFIX: &str = "project_board:";
const GITHUB_DISPLAY_PREFIX: &str = "github_display:";

const SCHEMA_DDL: &str = "
CREATE TABLE projects (id TEXT PRIMARY KEY, path TEXT, kit_json TEXT);
CREATE TABLE runs (project TEXT, run TEXT, origin TEXT, card_state TEXT, desired TEXT, row_json TEXT, PRIMARY KEY (project, run));
CREATE TABLE cards (project TEXT, key TEXT, origin TEXT, title TEXT, provider TEXT, host TEXT, request_id TEXT, run TEXT, card_state TEXT, exec_args_json TEXT, PRIMARY KEY (project, key));
CREATE TABLE meta (k TEXT PRIMARY KEY, v TEXT);
";

struct ExpectedColumn {
    name: &'static str,
    col_type: &'static str,
    pk: i64,
}

const EXPECTED_TABLES: &[(&str, &[ExpectedColumn])] = &[
    (
        "cards",
        &[
            ExpectedColumn {
                name: "project",
                col_type: "TEXT",
                pk: 1,
            },
            ExpectedColumn {
                name: "key",
                col_type: "TEXT",
                pk: 2,
            },
            ExpectedColumn {
                name: "origin",
                col_type: "TEXT",
                pk: 0,
            },
            ExpectedColumn {
                name: "title",
                col_type: "TEXT",
                pk: 0,
            },
            ExpectedColumn {
                name: "provider",
                col_type: "TEXT",
                pk: 0,
            },
            ExpectedColumn {
                name: "host",
                col_type: "TEXT",
                pk: 0,
            },
            ExpectedColumn {
                name: "request_id",
                col_type: "TEXT",
                pk: 0,
            },
            ExpectedColumn {
                name: "run",
                col_type: "TEXT",
                pk: 0,
            },
            ExpectedColumn {
                name: "card_state",
                col_type: "TEXT",
                pk: 0,
            },
            ExpectedColumn {
                name: "exec_args_json",
                col_type: "TEXT",
                pk: 0,
            },
        ],
    ),
    (
        "meta",
        &[
            ExpectedColumn {
                name: "k",
                col_type: "TEXT",
                pk: 1,
            },
            ExpectedColumn {
                name: "v",
                col_type: "TEXT",
                pk: 0,
            },
        ],
    ),
    (
        "projects",
        &[
            ExpectedColumn {
                name: "id",
                col_type: "TEXT",
                pk: 1,
            },
            ExpectedColumn {
                name: "path",
                col_type: "TEXT",
                pk: 0,
            },
            ExpectedColumn {
                name: "kit_json",
                col_type: "TEXT",
                pk: 0,
            },
        ],
    ),
    (
        "runs",
        &[
            ExpectedColumn {
                name: "project",
                col_type: "TEXT",
                pk: 1,
            },
            ExpectedColumn {
                name: "run",
                col_type: "TEXT",
                pk: 2,
            },
            ExpectedColumn {
                name: "origin",
                col_type: "TEXT",
                pk: 0,
            },
            ExpectedColumn {
                name: "card_state",
                col_type: "TEXT",
                pk: 0,
            },
            ExpectedColumn {
                name: "desired",
                col_type: "TEXT",
                pk: 0,
            },
            ExpectedColumn {
                name: "row_json",
                col_type: "TEXT",
                pk: 0,
            },
        ],
    ),
];

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct ProjectionApplyReport {
    pub rebuilt: bool,
    pub committed_projects: usize,
    pub pruned_projects: usize,
    pub validation_errors: Vec<String>,
}

#[derive(Debug, Clone)]
pub struct ProjectionWriter {
    db_path: PathBuf,
}

impl ProjectionWriter {
    pub fn for_data_dir(data_dir: &Path) -> Self {
        Self {
            db_path: data_dir.join("projection.db"),
        }
    }

    pub fn db_path(&self) -> &Path {
        &self.db_path
    }

    pub fn apply_snapshot_json(&self, raw_json: &str) -> Result<ProjectionApplyReport, DbError> {
        let parsed: Value =
            serde_json::from_str(raw_json.trim()).map_err(|err| DbError::InvalidInput {
                code: "invalid_projection_snapshot",
                message: format!("Invalid af-board/1 JSON: {err}"),
            })?;
        self.apply_snapshot_value(&parsed)
    }

    pub fn apply_snapshot_value(&self, snapshot: &Value) -> Result<ProjectionApplyReport, DbError> {
        let validated = parse_and_validate_snapshot(snapshot)?;
        let (mut conn, mut rebuilt) = self.open_or_rebuild()?;
        match apply_validated_snapshot(&conn, &validated) {
            Ok((committed_projects, pruned_projects, mut write_errors)) => {
                let mut validation_errors = validated.validation_errors;
                validation_errors.append(&mut write_errors);
                Ok(ProjectionApplyReport {
                    rebuilt,
                    committed_projects,
                    pruned_projects,
                    validation_errors,
                })
            }
            Err(err) if is_corruption_or_schema_db_error(&err) => {
                drop(conn);
                conn = self.rebuild_fresh()?;
                rebuilt = true;
                let (committed_projects, pruned_projects, mut write_errors) =
                    apply_validated_snapshot(&conn, &validated)?;
                let mut validation_errors = validated.validation_errors;
                validation_errors.append(&mut write_errors);
                Ok(ProjectionApplyReport {
                    rebuilt,
                    committed_projects,
                    pruned_projects,
                    validation_errors,
                })
            }
            Err(err) => Err(err),
        }
    }

    fn open_or_rebuild(&self) -> Result<(Connection, bool), DbError> {
        if let Some(parent) = self.db_path.parent() {
            fs::create_dir_all(parent)?;
        }
        if self.db_path.exists() && has_valid_sqlite_header(&self.db_path) {
            if let Ok(conn) = Connection::open(&self.db_path) {
                if configure_connection(&conn).is_ok() && has_valid_schema(&conn) {
                    return Ok((conn, false));
                }
            }
        }
        let conn = self.rebuild_fresh()?;
        Ok((conn, true))
    }

    fn rebuild_fresh(&self) -> Result<Connection, DbError> {
        remove_db_files(&self.db_path)?;
        if let Some(parent) = self.db_path.parent() {
            fs::create_dir_all(parent)?;
        }
        let conn = Connection::open(&self.db_path)?;
        configure_connection(&conn)?;
        conn.execute_batch(SCHEMA_DDL)?;
        Ok(conn)
    }
}

struct ValidatedProject {
    id: String,
    path: String,
    kit_json: String,
    runs: Vec<ValidatedRun>,
    cards: Vec<ValidatedCard>,
    board_meta_base: Map<String, Value>,
}

struct ValidatedRun {
    run: String,
    origin: Option<String>,
    card_state: String,
    desired: String,
    row_json: String,
}

struct ValidatedCard {
    key: String,
    origin: Option<String>,
    title: Option<String>,
    provider: Option<String>,
    host: Option<String>,
    request_id: Option<String>,
    run: Option<String>,
    card_state: String,
    exec_args_json: Option<String>,
}

struct ValidatedSnapshot {
    schema: String,
    state_root: String,
    global_json: String,
    self_json: String,
    project_order: Vec<String>,
    active_ids: HashSet<String>,
    duplicate_ids: HashSet<String>,
    registry_complete: bool,
    complete_worktrees: bool,
    projects: Vec<ValidatedProject>,
    validation_errors: Vec<String>,
}

fn parse_and_validate_snapshot(snapshot: &Value) -> Result<ValidatedSnapshot, DbError> {
    let Some(root) = snapshot.as_object() else {
        return Err(DbError::InvalidInput {
            code: "invalid_projection_snapshot",
            message: "Invalid af-board/1 snapshot: root must be a JSON object".to_string(),
        });
    };
    let schema = root
        .get("schema")
        .and_then(Value::as_str)
        .unwrap_or_default();
    if schema != BOARD_SCHEMA_V1 {
        return Err(DbError::InvalidInput {
            code: "invalid_projection_snapshot",
            message: format!("Invalid af-board/1 snapshot schema '{schema}'"),
        });
    }
    let Some(raw_projects) = root.get("projects").and_then(Value::as_array) else {
        return Err(DbError::InvalidInput {
            code: "invalid_projection_snapshot",
            message: "Invalid af-board/1 snapshot: missing 'projects' array".to_string(),
        });
    };

    let mut active_ids = HashSet::new();
    let mut duplicate_ids = HashSet::new();
    let mut project_order = Vec::new();
    let mut projects = Vec::new();
    let mut validation_errors = Vec::new();
    let mut registry_complete = true;
    let mut complete_worktrees = true;

    for (idx, raw_entry) in raw_projects.iter().enumerate() {
        let Some(entry_obj) = raw_entry.as_object() else {
            registry_complete = false;
            complete_worktrees = false;
            validation_errors.push(format!("Invalid snapshot project at index {idx}"));
            continue;
        };
        let entry_id = entry_obj
            .get("id")
            .and_then(Value::as_str)
            .filter(|s| !s.is_empty());
        if let Some(id) = entry_id {
            if !active_ids.insert(id.to_string()) {
                duplicate_ids.insert(id.to_string());
            }
            project_order.push(id.to_string());
        } else {
            registry_complete = false;
        }
        if entry_obj
            .get("error")
            .is_some_and(|v| !v.is_null() && v.as_str().is_none_or(|s| !s.is_empty()))
        {
            registry_complete = false;
            complete_worktrees = false;
            continue;
        }

        match validate_project_entry(entry_obj, idx) {
            Ok((proj, proj_worktrees_ok)) => {
                if !proj_worktrees_ok {
                    complete_worktrees = false;
                }
                projects.push(proj);
            }
            Err(err_msg) => {
                complete_worktrees = false;
                validation_errors.push(err_msg);
            }
        }
    }

    let state_root = root
        .get("state_root")
        .and_then(Value::as_str)
        .unwrap_or_default()
        .to_string();
    let global_json = serde_json::to_string(root.get("global").unwrap_or(&Value::Null))?;
    let self_json = serde_json::to_string(root.get("self").unwrap_or(&Value::Null))?;

    Ok(ValidatedSnapshot {
        schema: schema.to_string(),
        state_root,
        global_json,
        self_json,
        project_order,
        active_ids,
        duplicate_ids,
        registry_complete,
        complete_worktrees,
        projects,
        validation_errors,
    })
}

fn validate_project_entry(
    entry: &Map<String, Value>,
    idx: usize,
) -> Result<(ValidatedProject, bool), String> {
    let Some(id) = entry
        .get("id")
        .and_then(Value::as_str)
        .filter(|s| !s.is_empty())
    else {
        return Err(format!("Invalid snapshot project id at index {idx}"));
    };
    let Some(path) = entry.get("path").and_then(Value::as_str) else {
        return Err(format!("Invalid snapshot project path for {id}"));
    };
    let Some(board) = entry.get("board").and_then(Value::as_object) else {
        return Err(format!("Invalid snapshot board object for {id}"));
    };
    let Some(raw_runs) = board.get("runs").and_then(Value::as_array) else {
        return Err(format!("Invalid snapshot board.runs for {id}"));
    };
    let raw_cards = match board.get("cards") {
        Some(Value::Array(arr)) => arr.as_slice(),
        None => &[],
        Some(_) => return Err(format!("Invalid snapshot board.cards for {id}")),
    };
    let raw_prs = match board.get("prs") {
        Some(Value::Array(arr)) => {
            validate_pr_rows(arr, id)?;
            arr.clone()
        }
        None => Vec::new(),
        Some(_) => return Err(format!("Invalid snapshot board.prs for {id}")),
    };

    let mut seen_runs = HashSet::new();
    let mut runs = Vec::with_capacity(raw_runs.len());
    let mut worktrees_complete = true;
    for (j, item) in raw_runs.iter().enumerate() {
        let Some(run_obj) = item.as_object() else {
            return Err(format!("Invalid snapshot run at index {j} for {id}"));
        };
        let Some(run_id) = run_obj
            .get("run")
            .and_then(Value::as_str)
            .filter(|s| !s.is_empty())
        else {
            return Err(format!("Invalid snapshot run id at index {j} for {id}"));
        };
        if !seen_runs.insert(run_id.to_string()) {
            return Err(format!("Duplicate snapshot run id '{run_id}' for {id}"));
        }
        let Some(desired) = run_obj.get("desired").and_then(Value::as_str) else {
            return Err(format!("Invalid snapshot run desired for {id}/{run_id}"));
        };
        let Some(card_state) = run_obj.get("card_state").and_then(Value::as_str) else {
            return Err(format!("Invalid snapshot run card_state for {id}/{run_id}"));
        };
        match run_obj.get("worktree") {
            Some(Value::String(wt)) => {
                if !is_valid_worktree_path(wt) {
                    worktrees_complete = false;
                }
            }
            Some(Value::Null) | None => {
                if card_state == "WORKING" {
                    worktrees_complete = false;
                }
            }
            Some(_) => {
                worktrees_complete = false;
            }
        }
        let origin = run_obj
            .get("origin")
            .and_then(Value::as_str)
            .map(ToString::to_string);
        let row_json = serde_json::to_string(item)
            .map_err(|err| format!("Failed to serialize run {id}/{run_id}: {err}"))?;
        runs.push(ValidatedRun {
            run: run_id.to_string(),
            origin,
            card_state: card_state.to_string(),
            desired: desired.to_string(),
            row_json,
        });
    }

    let mut seen_cards = HashSet::new();
    let mut cards = Vec::with_capacity(raw_cards.len());
    for (j, item) in raw_cards.iter().enumerate() {
        let Some(card_obj) = item.as_object() else {
            return Err(format!("Invalid snapshot card at index {j} for {id}"));
        };
        let Some(key) = card_obj
            .get("key")
            .and_then(Value::as_str)
            .filter(|s| !s.is_empty())
        else {
            return Err(format!("Invalid snapshot card key at index {j} for {id}"));
        };
        if !seen_cards.insert(key.to_string()) {
            return Err(format!("Duplicate snapshot card key '{key}' for {id}"));
        }
        let Some(card_state) = card_obj.get("card_state").and_then(Value::as_str) else {
            return Err(format!("Invalid snapshot card_state for {id}/{key}"));
        };
        let exec_args_json = match card_obj.get("exec_args") {
            Some(Value::Array(arr)) if !arr.is_empty() => {
                if !arr.iter().all(Value::is_string) {
                    return Err(format!("Invalid snapshot card exec_args for {id}/{key}"));
                }
                Some(
                    serde_json::to_string(arr)
                        .map_err(|err| format!("Failed to serialize exec_args: {err}"))?,
                )
            }
            Some(Value::Array(_)) | Some(Value::Null) | None => None,
            Some(_) => return Err(format!("Invalid snapshot card exec_args for {id}/{key}")),
        };
        cards.push(ValidatedCard {
            key: key.to_string(),
            origin: card_obj
                .get("origin")
                .and_then(Value::as_str)
                .map(ToString::to_string),
            title: card_obj
                .get("title")
                .and_then(Value::as_str)
                .map(ToString::to_string),
            provider: card_obj
                .get("provider")
                .and_then(Value::as_str)
                .map(ToString::to_string),
            host: card_obj
                .get("host")
                .and_then(Value::as_str)
                .map(ToString::to_string),
            request_id: card_obj
                .get("request_id")
                .and_then(Value::as_str)
                .map(ToString::to_string),
            run: card_obj
                .get("run")
                .and_then(Value::as_str)
                .map(ToString::to_string),
            card_state: card_state.to_string(),
            exec_args_json,
        });
    }

    let kit_val = entry
        .get("kit")
        .or_else(|| board.get("kit"))
        .unwrap_or(&Value::Null);
    let kit_json = serde_json::to_string(kit_val)
        .map_err(|err| format!("Failed to serialize kit for {id}: {err}"))?;

    let mut board_meta_base = Map::new();
    board_meta_base.insert(
        "control".to_string(),
        board.get("control").cloned().unwrap_or(Value::Null),
    );
    board_meta_base.insert(
        "scope".to_string(),
        board.get("scope").cloned().unwrap_or(Value::Null),
    );
    board_meta_base.insert(
        "requests".to_string(),
        board
            .get("requests")
            .filter(|v| v.is_array())
            .cloned()
            .unwrap_or_else(|| json!([])),
    );
    board_meta_base.insert("prs".to_string(), Value::Array(raw_prs));
    board_meta_base.insert(
        "roles".to_string(),
        board
            .get("roles")
            .filter(|v| v.is_array())
            .cloned()
            .unwrap_or_else(|| json!([])),
    );
    board_meta_base.insert(
        "capacity".to_string(),
        board.get("capacity").cloned().unwrap_or(Value::Null),
    );
    board_meta_base.insert(
        "project".to_string(),
        board.get("project").cloned().unwrap_or(Value::Null),
    );

    Ok((
        ValidatedProject {
            id: id.to_string(),
            path: path.to_string(),
            kit_json,
            runs,
            cards,
            board_meta_base,
        },
        worktrees_complete,
    ))
}

fn validate_pr_rows(prs: &[Value], project_id: &str) -> Result<(), String> {
    for (idx, pr) in prs.iter().enumerate() {
        let Some(obj) = pr.as_object() else {
            return Err(format!(
                "Invalid snapshot PR row at index {idx} for {project_id}"
            ));
        };
        let valid_run = obj
            .get("run")
            .and_then(Value::as_str)
            .is_some_and(is_valid_pr_run_id);
        let valid_sha = obj
            .get("sha")
            .and_then(Value::as_str)
            .is_some_and(|s| !s.trim().is_empty());
        let valid_url = obj
            .get("url")
            .and_then(Value::as_str)
            .is_some_and(|s| !s.trim().is_empty());
        let valid_merged = obj.get("merged").and_then(Value::as_bool).is_some();
        if !(valid_run && valid_sha && valid_url && valid_merged) {
            return Err(format!(
                "Invalid snapshot PR row at index {idx} for {project_id}"
            ));
        }
    }
    Ok(())
}

fn is_valid_pr_run_id(run: &str) -> bool {
    let mut bytes = run.bytes();
    let Some(first) = bytes.next() else {
        return false;
    };
    first.is_ascii_alphanumeric()
        && bytes.all(|b| b.is_ascii_alphanumeric() || matches!(b, b'_' | b'.' | b'-'))
}

fn is_valid_worktree_path(path: &str) -> bool {
    !path.is_empty() && !path.contains('\0') && Path::new(path).is_absolute()
}

fn apply_validated_snapshot(
    conn: &Connection,
    snapshot: &ValidatedSnapshot,
) -> Result<(usize, usize, Vec<String>), DbError> {
    let was_initialized = conn
        .query_row(
            "SELECT 1 FROM meta WHERE k = 'board_schema' LIMIT 1",
            [],
            |r| r.get::<_, i64>(0),
        )
        .optional()?
        .is_some();

    let mut committed_projects = 0usize;
    let mut write_errors = Vec::new();
    for proj in &snapshot.projects {
        let snapshot_verified = !snapshot.duplicate_ids.contains(&proj.id);
        match run_in_immediate_tx(conn, || {
            if !snapshot_verified && has_stored_project_verification(conn, &proj.id)? {
                return Ok(false);
            }
            write_project_to_db(conn, proj, snapshot_verified)?;
            Ok(true)
        }) {
            Ok(true) => committed_projects += 1,
            Ok(false) => {}
            Err(err) if is_constraint_db_error(&err) => {
                write_errors.push(format!("{}: {err}", proj.id));
            }
            Err(err) => return Err(err),
        }
    }

    let pruned_projects = run_in_immediate_tx(conn, || {
        let pruned = if snapshot.registry_complete {
            prune_projects_from_db(conn, &snapshot.active_ids)?
        } else {
            0
        };
        let mut upsert_meta = conn.prepare("INSERT OR REPLACE INTO meta (k, v) VALUES (?1, ?2)")?;
        if was_initialized
            || (snapshot.complete_worktrees
                && snapshot.validation_errors.is_empty()
                && write_errors.is_empty())
        {
            upsert_meta.execute(params!["board_schema", snapshot.schema])?;
        }
        upsert_meta.execute(params!["state_root", snapshot.state_root])?;
        upsert_meta.execute(params!["global_json", snapshot.global_json])?;
        upsert_meta.execute(params!["self_json", snapshot.self_json])?;
        let order_json = serde_json::to_string(&snapshot.project_order)?;
        upsert_meta.execute(params!["project_order_json", order_json])?;
        Ok(pruned)
    })?;

    Ok((committed_projects, pruned_projects, write_errors))
}

fn has_stored_project_verification(conn: &Connection, project_id: &str) -> Result<bool, DbError> {
    let key = format!("{PROJECT_BOARD_PREFIX}{project_id}");
    let raw: Option<String> = conn
        .query_row("SELECT v FROM meta WHERE k = ?1 LIMIT 1", [&key], |r| {
            r.get(0)
        })
        .optional()?;
    let verified = raw
        .as_deref()
        .and_then(|s| serde_json::from_str::<Value>(s).ok())
        .and_then(|v| v.get("snapshot_verified").and_then(Value::as_bool))
        .unwrap_or(false);
    Ok(verified)
}

fn write_project_to_db(
    conn: &Connection,
    proj: &ValidatedProject,
    snapshot_verified: bool,
) -> Result<(), DbError> {
    conn.execute(
        "INSERT OR REPLACE INTO projects (id, path, kit_json) VALUES (?1, ?2, ?3)",
        params![proj.id, proj.path, proj.kit_json],
    )?;
    conn.execute("DELETE FROM runs WHERE project = ?1", [&proj.id])?;
    {
        let mut insert_run = conn.prepare(
            "INSERT INTO runs (project, run, origin, card_state, desired, row_json) VALUES (?1, ?2, ?3, ?4, ?5, ?6)",
        )?;
        for r in &proj.runs {
            insert_run.execute(params![
                proj.id,
                r.run,
                r.origin,
                r.card_state,
                r.desired,
                r.row_json
            ])?;
        }
    }
    conn.execute("DELETE FROM cards WHERE project = ?1", [&proj.id])?;
    {
        let mut insert_card = conn.prepare(
            "INSERT INTO cards (project, key, origin, title, provider, host, request_id, run, card_state, exec_args_json) VALUES (?1, ?2, ?3, ?4, ?5, ?6, ?7, ?8, ?9, ?10)",
        )?;
        for c in &proj.cards {
            insert_card.execute(params![
                proj.id,
                c.key,
                c.origin,
                c.title,
                c.provider,
                c.host,
                c.request_id,
                c.run,
                c.card_state,
                c.exec_args_json
            ])?;
        }
    }
    let mut meta_obj = proj.board_meta_base.clone();
    if snapshot_verified {
        meta_obj.insert("snapshot_verified".to_string(), Value::Bool(true));
    }
    let meta_json = serde_json::to_string(&Value::Object(meta_obj))?;
    let meta_key = format!("{PROJECT_BOARD_PREFIX}{}", proj.id);
    conn.execute(
        "INSERT OR REPLACE INTO meta (k, v) VALUES (?1, ?2)",
        params![meta_key, meta_json],
    )?;
    Ok(())
}

fn prune_projects_from_db(
    conn: &Connection,
    active_ids: &HashSet<String>,
) -> Result<usize, DbError> {
    let existing: Vec<String> = {
        let mut stmt = conn.prepare("SELECT id FROM projects")?;
        stmt.query_map([], |r| r.get::<_, String>(0))?
            .collect::<Result<Vec<_>, _>>()?
    };
    let mut pruned = 0usize;
    for id in existing {
        if active_ids.contains(&id) {
            continue;
        }
        conn.execute("DELETE FROM runs WHERE project = ?1", [&id])?;
        conn.execute("DELETE FROM cards WHERE project = ?1", [&id])?;
        conn.execute("DELETE FROM projects WHERE id = ?1", [&id])?;
        conn.execute(
            "DELETE FROM meta WHERE k = ?1",
            [format!("{PROJECT_BOARD_PREFIX}{id}")],
        )?;
        conn.execute(
            "DELETE FROM meta WHERE k = ?1",
            [format!("{GITHUB_DISPLAY_PREFIX}{id}")],
        )?;
        pruned += 1;
    }
    Ok(pruned)
}

fn run_in_immediate_tx<T>(
    conn: &Connection,
    f: impl FnOnce() -> Result<T, DbError>,
) -> Result<T, DbError> {
    conn.execute_batch("BEGIN IMMEDIATE;")?;
    match f() {
        Ok(val) => {
            conn.execute_batch("COMMIT;")?;
            Ok(val)
        }
        Err(err) => {
            let _ = conn.execute_batch("ROLLBACK;");
            Err(err)
        }
    }
}

fn configure_connection(conn: &Connection) -> Result<(), rusqlite::Error> {
    conn.execute_batch(
        "PRAGMA journal_mode = WAL;
         PRAGMA synchronous = NORMAL;
         PRAGMA busy_timeout = 5000;
         PRAGMA cache_size = -1024;
         PRAGMA wal_autocheckpoint = 1000;
         PRAGMA journal_size_limit = 8388608;
         PRAGMA mmap_size = 0;
         PRAGMA temp_store = FILE;",
    )
}

fn has_valid_sqlite_header(db_path: &Path) -> bool {
    let Ok(mut file) = File::open(db_path) else {
        return false;
    };
    let mut header = [0u8; 16];
    if file.read_exact(&mut header).is_err() {
        return false;
    }
    &header == SQLITE_HEADER
}

fn has_valid_schema(conn: &Connection) -> bool {
    let Ok(mut stmt) = conn.prepare(
        "SELECT name FROM sqlite_master WHERE type = 'table' AND name NOT LIKE 'sqlite_%' ORDER BY name",
    ) else {
        return false;
    };
    let Ok(rows) = stmt.query_map([], |r| r.get::<_, String>(0)) else {
        return false;
    };
    let existing: Vec<String> = match rows.collect::<Result<Vec<_>, _>>() {
        Ok(list) => list,
        Err(_) => return false,
    };
    if existing.len() != EXPECTED_TABLES.len() {
        return false;
    }
    let expected_map: HashMap<&str, &[ExpectedColumn]> = EXPECTED_TABLES.iter().copied().collect();
    for (idx, (expected_name, _)) in EXPECTED_TABLES.iter().enumerate() {
        if existing.get(idx).map(String::as_str) != Some(*expected_name) {
            return false;
        }
    }
    for (table_name, expected_cols) in expected_map {
        let pragma_sql = format!("PRAGMA table_info(\"{table_name}\")");
        let Ok(mut col_stmt) = conn.prepare(&pragma_sql) else {
            return false;
        };
        let Ok(col_rows) = col_stmt.query_map([], |r| {
            Ok((
                r.get::<_, String>(1)?,
                r.get::<_, String>(2)?,
                r.get::<_, i64>(5)?,
            ))
        }) else {
            return false;
        };
        let actual_cols: Vec<(String, String, i64)> = match col_rows.collect::<Result<Vec<_>, _>>()
        {
            Ok(list) => list,
            Err(_) => return false,
        };
        if actual_cols.len() != expected_cols.len() {
            return false;
        }
        for (actual, expected) in actual_cols.iter().zip(expected_cols.iter()) {
            if actual.0 != expected.name
                || !actual.1.eq_ignore_ascii_case(expected.col_type)
                || actual.2 != expected.pk
            {
                return false;
            }
        }
    }
    conn.query_row("PRAGMA quick_check(1)", [], |r| r.get::<_, String>(0))
        .ok()
        .as_deref()
        == Some("ok")
}

fn remove_db_files(db_path: &Path) -> Result<(), DbError> {
    let base = db_path.display().to_string();
    for suffix in ["", "-wal", "-shm", "-journal"] {
        let candidate = PathBuf::from(format!("{base}{suffix}"));
        match fs::remove_file(&candidate) {
            Ok(()) => {}
            Err(err) if err.kind() == std::io::ErrorKind::NotFound => {}
            Err(err) => return Err(DbError::Io(err)),
        }
    }
    Ok(())
}

fn is_constraint_db_error(err: &DbError) -> bool {
    matches!(
        err,
        DbError::Sqlite(rusqlite::Error::SqliteFailure(code, _))
            if code.code == rusqlite::ErrorCode::ConstraintViolation
    )
}

fn is_corruption_or_schema_db_error(err: &DbError) -> bool {
    matches!(
        err,
        DbError::Sqlite(rusqlite::Error::SqliteFailure(code, _))
            if matches!(
                code.code,
                rusqlite::ErrorCode::DatabaseCorrupt
                    | rusqlite::ErrorCode::NotADatabase
                    | rusqlite::ErrorCode::SchemaChanged
            )
    )
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::projection::{ProjectionPrShaLookup, ProjectionReader};

    fn temp_dir(label: &str) -> PathBuf {
        let dir = std::env::temp_dir().join(format!(
            "af-proj-writer-{label}-{}-{}",
            std::process::id(),
            uuid::Uuid::new_v4()
        ));
        fs::create_dir_all(&dir).expect("mkdir");
        dir
    }

    fn sample_snapshot(project_id: &str, repo: &str, wt: &str, sha: &str) -> Value {
        json!({
            "schema": "af-board/1",
            "state_root": "/tmp/state",
            "global": { "hold": null, "roles": [] },
            "self": { "version": "0.1.0" },
            "projects": [
                {
                    "id": project_id,
                    "path": repo,
                    "kit": { "version": "1.0.0" },
                    "board": {
                        "schema": "af-board/1",
                        "runs": [
                            {
                                "run": "run-1",
                                "origin": "card:1",
                                "desired": "done",
                                "card_state": "PR_OPEN",
                                "worktree": wt
                            }
                        ],
                        "requests": [],
                        "cards": [
                            {
                                "key": "card:1",
                                "origin": "card:1",
                                "title": "T1",
                                "provider": "claude",
                                "host": "h1",
                                "request_id": "req-1",
                                "run": "run-1",
                                "card_state": "PR_OPEN",
                                "exec_args": ["--permission-mode", "auto"]
                            }
                        ],
                        "prs": [
                            {
                                "run": "run-1",
                                "sha": sha,
                                "url": "https://example.invalid/pr/1",
                                "number": 1,
                                "merged": false
                            }
                        ],
                        "roles": [],
                        "scope": null,
                        "control": { "hold": null },
                        "project": { "id": project_id },
                        "capacity": { "max_live_runs": 2, "counted": 0 }
                    }
                }
            ]
        })
    }

    #[test]
    fn apply_snapshot_writes_four_tables_prunes_and_recovers_corrupt_file() {
        let dir = temp_dir("basic");
        let writer = ProjectionWriter::for_data_dir(&dir);
        let reader = ProjectionReader::for_data_dir(&dir);

        let sha = "abcdef0123456789abcdef0123456789abcdef01";
        let report = writer
            .apply_snapshot_value(&sample_snapshot("proj-a", "/tmp/repo-a", "/tmp/wt-a", sha))
            .expect("apply snapshot");
        assert!(report.rebuilt);
        assert_eq!(report.committed_projects, 1);
        assert!(reader.is_initialized());
        assert_eq!(
            reader
                .lookup_pr_commit_sha("proj-a", Some("/tmp/repo-a"), Some("run-1"))
                .expect("lookup"),
            ProjectionPrShaLookup::Found(sha.to_string())
        );

        let report2 = writer
            .apply_snapshot_value(&sample_snapshot("proj-b", "/tmp/repo-b", "/tmp/wt-b", sha))
            .expect("apply second snapshot");
        assert!(!report2.rebuilt);
        assert_eq!(report2.pruned_projects, 1);
        let state = reader.build_af_state_json(Some("/tmp/state"));
        assert_eq!(state["projects"].as_array().map(Vec::len), Some(1));
        assert_eq!(state["projects"][0]["id"], "proj-b");
        assert_eq!(
            state["cards"][0]["exec_args"],
            json!(["--permission-mode", "auto"])
        );

        fs::write(dir.join("projection.db"), b"corrupt-bytes").expect("corrupt");
        let report3 = writer
            .apply_snapshot_value(&sample_snapshot("proj-b", "/tmp/repo-b", "/tmp/wt-b", sha))
            .expect("rebuild corrupt");
        assert!(report3.rebuilt);
        assert!(reader.is_initialized());

        let _ = fs::remove_dir_all(&dir);
    }

    #[test]
    fn invalid_snapshot_does_not_create_or_overwrite_projection_db() {
        let dir = temp_dir("invalid");
        let writer = ProjectionWriter::for_data_dir(&dir);
        let err = writer
            .apply_snapshot_json(r#"{"schema":"wrong/1","projects":[]}"#)
            .expect_err("wrong schema must fail");
        assert!(matches!(err, DbError::InvalidInput { .. }));
        assert!(!dir.join("projection.db").exists());
        let _ = fs::remove_dir_all(&dir);
    }
}
