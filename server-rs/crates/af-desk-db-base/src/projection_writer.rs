use std::collections::{HashMap, HashSet};
use std::fs::{self, File};
use std::io::Read;
use std::path::{Path, PathBuf};

use rusqlite::{Connection, OptionalExtension, params};
use serde_json::{Map, Value, json};

use af_desk_db_core::DbError;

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
    pub project_errors: Vec<String>,
}

impl ProjectionApplyReport {
    pub fn is_complete(&self) -> bool {
        self.validation_errors.is_empty() && self.project_errors.is_empty()
    }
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

    pub fn recover_interrupted_write(&self) -> Result<(), DbError> {
        let mut journal = self.db_path.clone().into_os_string();
        journal.push("-journal");
        if !is_plain_file(Path::new(&journal))
            || !is_plain_file(&self.db_path)
            || !has_valid_sqlite_header(&self.db_path)
        {
            return Ok(());
        }
        let conn = Connection::open_with_flags(
            &self.db_path,
            rusqlite::OpenFlags::SQLITE_OPEN_READ_WRITE | rusqlite::OpenFlags::SQLITE_OPEN_NO_MUTEX,
        )?;
        conn.busy_timeout(std::time::Duration::from_millis(5000))?;
        conn.query_row("SELECT count(*) FROM sqlite_master", [], |r| {
            r.get::<_, i64>(0)
        })?;
        Ok(())
    }

    pub fn apply_snapshot_json(&self, raw_json: &str) -> Result<ProjectionApplyReport, DbError> {
        let parsed: Value =
            serde_json::from_str(raw_json.trim()).map_err(|err| DbError::InvalidInput {
                code: "invalid_projection_snapshot",
                message: format!("Invalid af-board/1 JSON: {err}"),
            })?;
        self.apply_snapshot_value_inner(&parsed, true)
    }

    pub fn apply_snapshot_json_without_corrupt_rebuild(
        &self,
        raw_json: &str,
    ) -> Result<ProjectionApplyReport, DbError> {
        let parsed: Value =
            serde_json::from_str(raw_json.trim()).map_err(|err| DbError::InvalidInput {
                code: "invalid_projection_snapshot",
                message: format!("Invalid af-board/1 JSON: {err}"),
            })?;
        self.apply_snapshot_value_inner(&parsed, false)
    }

    pub fn apply_snapshot_value(&self, snapshot: &Value) -> Result<ProjectionApplyReport, DbError> {
        self.apply_snapshot_value_inner(snapshot, true)
    }

    fn apply_snapshot_value_inner(
        &self,
        snapshot: &Value,
        allow_corrupt_rebuild: bool,
    ) -> Result<ProjectionApplyReport, DbError> {
        let validated = parse_and_validate_snapshot(snapshot)?;
        if !allow_corrupt_rebuild
            && self.db_path.exists()
            && !is_existing_projection_db_intact(&self.db_path)
        {
            return Err(DbError::InvalidInput {
                code: "corrupt_projection_db",
                message: format!(
                    "Refusing to auto-rebuild corrupt projection database \"{}\"",
                    self.db_path.display()
                ),
            });
        }
        if let Some(conn) = self.try_open_valid_existing()? {
            match apply_validated_snapshot(&conn, &validated) {
                Ok((committed_projects, pruned_projects, mut write_errors)) => {
                    let mut validation_errors = validated.validation_errors;
                    validation_errors.append(&mut write_errors);
                    return Ok(ProjectionApplyReport {
                        rebuilt: false,
                        committed_projects,
                        pruned_projects,
                        validation_errors,
                        project_errors: validated.project_errors,
                    });
                }
                Err(err) if is_corruption_or_schema_db_error(&err) => {
                    drop(conn);
                    if !allow_corrupt_rebuild {
                        return Err(err);
                    }
                }
                Err(err) => return Err(err),
            }
        }
        let (committed_projects, pruned_projects, mut write_errors) =
            self.rebuild_and_apply_atomically(&validated)?;
        let mut validation_errors = validated.validation_errors;
        validation_errors.append(&mut write_errors);
        Ok(ProjectionApplyReport {
            rebuilt: true,
            committed_projects,
            pruned_projects,
            validation_errors,
            project_errors: validated.project_errors,
        })
    }

    fn try_open_valid_existing(&self) -> Result<Option<Connection>, DbError> {
        if let Some(parent) = self.db_path.parent() {
            fs::create_dir_all(parent)?;
        }
        if self.db_path.exists()
            && has_valid_sqlite_header(&self.db_path)
            && let Ok(conn) = Connection::open(&self.db_path)
            && has_valid_schema(&conn)
            && configure_connection(&conn).is_ok()
        {
            return Ok(Some(conn));
        }
        Ok(None)
    }

    fn rebuild_and_apply_atomically(
        &self,
        validated: &ValidatedSnapshot,
    ) -> Result<(usize, usize, Vec<String>), DbError> {
        if let Some(parent) = self.db_path.parent() {
            fs::create_dir_all(parent)?;
        }
        let temp_path = sibling_temp_db_path(&self.db_path);
        let mut guard = TempDbCleanupGuard::new(temp_path.clone());
        let conn = Connection::open(&temp_path)?;
        configure_temp_rebuild_connection(&conn)?;
        let (committed_projects, write_errors) = run_in_immediate_tx(&conn, || {
            conn.execute_batch(SCHEMA_DDL)?;
            let mut committed = 0usize;
            let mut errors = Vec::new();
            for proj in &validated.projects {
                conn.execute_batch("SAVEPOINT proj_write;")?;
                match write_project_to_db(&conn, proj, true, 0) {
                    Ok(_) => {
                        conn.execute_batch("RELEASE SAVEPOINT proj_write;")?;
                        committed += 1;
                    }
                    Err(err) if is_constraint_db_error(&err) => {
                        let _ = conn.execute_batch(
                            "ROLLBACK TO SAVEPOINT proj_write; RELEASE SAVEPOINT proj_write;",
                        );
                        errors.push(format!("{}: {err}", proj.id));
                    }
                    Err(err) => {
                        let _ = conn.execute_batch(
                            "ROLLBACK TO SAVEPOINT proj_write; RELEASE SAVEPOINT proj_write;",
                        );
                        return Err(err);
                    }
                }
            }
            write_snapshot_meta(&conn, validated, false, &errors)?;
            Ok((committed, errors))
        })?;
        conn.close().map_err(|(_, err)| DbError::Sqlite(err))?;
        prepare_existing_db_for_atomic_replace(&self.db_path)?;
        fs::rename(&temp_path, &self.db_path)?;
        guard.disarm();
        Ok((committed_projects, 0, write_errors))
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

#[derive(PartialEq, Eq)]
struct ValidatedRun {
    run: String,
    origin: Option<String>,
    card_state: String,
    desired: String,
    row_json: String,
}

#[derive(PartialEq, Eq)]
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
    registry_complete: bool,
    complete_worktrees: bool,
    projects: Vec<ValidatedProject>,
    validation_errors: Vec<String>,
    project_errors: Vec<String>,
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

    let mut id_counts: HashMap<String, usize> = HashMap::new();
    for raw_entry in raw_projects {
        if let Some(id) = raw_entry
            .as_object()
            .and_then(|o| o.get("id"))
            .and_then(Value::as_str)
            .filter(|s| !s.is_empty())
        {
            *id_counts.entry(id.to_string()).or_insert(0) += 1;
        }
    }

    let mut active_ids = HashSet::new();
    let mut reported_duplicates = HashSet::new();
    let mut project_order = Vec::new();
    let mut projects = Vec::new();
    let mut validation_errors = Vec::new();
    let mut project_errors = Vec::new();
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
            active_ids.insert(id.to_string());
            if id_counts.get(id).copied().unwrap_or(0) > 1 {
                complete_worktrees = false;
                if reported_duplicates.insert(id.to_string()) {
                    validation_errors.push(format!("Duplicate snapshot project id '{id}'"));
                }
                continue;
            }
            project_order.push(id.to_string());
        } else {
            registry_complete = false;
        }
        if let Some(err_val) = entry_obj
            .get("error")
            .filter(|v| !v.is_null() && v.as_str().is_none_or(|s| !s.is_empty()))
        {
            registry_complete = false;
            complete_worktrees = false;
            let label = entry_id.unwrap_or("<unknown>");
            project_errors.push(format!("Snapshot project '{label}' error: {err_val}"));
            continue;
        }

        match validate_project_entry(entry_obj, idx) {
            Ok(proj) => {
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
        registry_complete,
        complete_worktrees,
        projects,
        validation_errors,
        project_errors,
    })
}

fn validate_project_entry(
    entry: &Map<String, Value>,
    idx: usize,
) -> Result<ValidatedProject, String> {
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
                    return Err(format!("Invalid snapshot worktree path for {id}/{run_id}"));
                }
            }
            Some(Value::Null) | None => {
                if card_state == "WORKING" {
                    return Err(format!(
                        "Missing snapshot worktree for WORKING run {id}/{run_id}"
                    ));
                }
            }
            Some(_) => {
                return Err(format!("Invalid snapshot worktree type for {id}/{run_id}"));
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

    Ok(ValidatedProject {
        id: id.to_string(),
        path: path.to_string(),
        kit_json,
        runs,
        cards,
        board_meta_base,
    })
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
    let mut project_rowid = 0;
    for proj in &snapshot.projects {
        match run_in_immediate_tx(conn, || {
            write_project_to_db(conn, proj, true, project_rowid)
        }) {
            Ok(rowid) => {
                committed_projects += 1;
                project_rowid = rowid;
            }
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
        write_snapshot_meta(conn, snapshot, was_initialized, &write_errors)?;
        Ok(pruned)
    })?;

    Ok((committed_projects, pruned_projects, write_errors))
}

fn write_snapshot_meta(
    conn: &Connection,
    snapshot: &ValidatedSnapshot,
    was_initialized: bool,
    write_errors: &[String],
) -> Result<(), DbError> {
    if was_initialized
        || (snapshot.complete_worktrees
            && snapshot.validation_errors.is_empty()
            && snapshot.project_errors.is_empty()
            && write_errors.is_empty())
    {
        write_changed_meta(conn, "board_schema", &snapshot.schema)?;
    }
    write_changed_meta(conn, "state_root", &snapshot.state_root)?;
    write_changed_meta(conn, "global_json", &snapshot.global_json)?;
    write_changed_meta(conn, "self_json", &snapshot.self_json)?;
    let order_json = serde_json::to_string(&snapshot.project_order)?;
    write_changed_meta(conn, "project_order_json", &order_json)?;
    Ok(())
}

fn write_changed_meta(conn: &Connection, key: &str, value: &str) -> Result<(), DbError> {
    let found = conn
        .query_row(
            "SELECT 1 FROM meta WHERE k = ?1 AND v = ?2",
            params![key, value],
            |_| Ok(()),
        )
        .optional()?;
    if found.is_none() {
        conn.execute(
            "INSERT OR REPLACE INTO meta (k, v) VALUES (?1, ?2)",
            params![key, value],
        )?;
    }
    Ok(())
}

fn read_or_rewrite<T: Default>(
    conn: &Connection,
    stored: rusqlite::Result<T>,
) -> Result<T, DbError> {
    match stored {
        Ok(found) => Ok(found),
        Err(
            rusqlite::Error::InvalidColumnType(..)
            | rusqlite::Error::FromSqlConversionFailure(..)
            | rusqlite::Error::IntegralValueOutOfRange(..),
        ) if !conn.is_autocommit() => Ok(T::default()),
        Err(err) => Err(DbError::Sqlite(err)),
    }
}

fn stored_runs_match(conn: &Connection, proj: &ValidatedProject) -> rusqlite::Result<bool> {
    let mut stmt = conn.prepare(
        "SELECT rowid, run, origin, card_state, desired, row_json FROM runs WHERE project = ?1",
    )?;
    let mut stored = stmt
        .query_map([&proj.id], |r| {
            let row = ValidatedRun {
                run: r.get(1)?,
                origin: r.get(2)?,
                card_state: r.get(3)?,
                desired: r.get(4)?,
                row_json: r.get(5)?,
            };
            Ok((r.get::<_, i64>(0)?, row))
        })?
        .collect::<rusqlite::Result<Vec<_>>>()?;
    stored.sort_unstable_by_key(|(rowid, _)| *rowid);
    Ok(stored.iter().map(|(_, row)| row).eq(&proj.runs))
}

fn stored_cards_match(conn: &Connection, proj: &ValidatedProject) -> rusqlite::Result<bool> {
    let mut stmt = conn.prepare(
        "SELECT rowid, key, origin, title, provider, host, request_id, run, card_state, exec_args_json FROM cards WHERE project = ?1",
    )?;
    let mut stored = stmt
        .query_map([&proj.id], |r| {
            let row = ValidatedCard {
                key: r.get(1)?,
                origin: r.get(2)?,
                title: r.get(3)?,
                provider: r.get(4)?,
                host: r.get(5)?,
                request_id: r.get(6)?,
                run: r.get(7)?,
                card_state: r.get(8)?,
                exec_args_json: r.get(9)?,
            };
            Ok((r.get::<_, i64>(0)?, row))
        })?
        .collect::<rusqlite::Result<Vec<_>>>()?;
    stored.sort_unstable_by_key(|(rowid, _)| *rowid);
    Ok(stored.iter().map(|(_, row)| row).eq(&proj.cards))
}

fn write_project_to_db(
    conn: &Connection,
    proj: &ValidatedProject,
    snapshot_verified: bool,
    after_rowid: i64,
) -> Result<i64, DbError> {
    let stored_rowid = conn
        .query_row(
            "SELECT rowid FROM projects WHERE id = ?1 AND path = ?2 AND kit_json = ?3 AND rowid > ?4",
            params![proj.id, proj.path, proj.kit_json, after_rowid],
            |r| r.get::<_, i64>(0),
        )
        .optional()?;
    let rowid = match stored_rowid {
        Some(rowid) => rowid,
        None => {
            conn.execute(
                "INSERT OR REPLACE INTO projects (id, path, kit_json) VALUES (?1, ?2, ?3)",
                params![proj.id, proj.path, proj.kit_json],
            )?;
            conn.last_insert_rowid()
        }
    };
    if !read_or_rewrite(conn, stored_runs_match(conn, proj))? {
        conn.execute("DELETE FROM runs WHERE project = ?1", [&proj.id])?;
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
    if !read_or_rewrite(conn, stored_cards_match(conn, proj))? {
        conn.execute("DELETE FROM cards WHERE project = ?1", [&proj.id])?;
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
    write_changed_meta(conn, &meta_key, &meta_json)?;
    Ok(rowid)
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
    af_desk_db_core::with_write_tx(conn, |_| f())
}

fn configure_connection(conn: &Connection) -> Result<(), rusqlite::Error> {
    conn.execute_batch(
        "PRAGMA busy_timeout = 5000;
         PRAGMA synchronous = NORMAL;
         PRAGMA cache_size = -1024;
         PRAGMA mmap_size = 0;
         PRAGMA temp_store = FILE;",
    )?;
    let _ = conn.execute_batch("PRAGMA wal_checkpoint(TRUNCATE);");
    let mode: String = conn.query_row("PRAGMA journal_mode = DELETE;", [], |r| r.get(0))?;
    if !mode.eq_ignore_ascii_case("delete") {
        return Err(rusqlite::Error::SqliteFailure(
            rusqlite::ffi::Error::new(rusqlite::ffi::SQLITE_BUSY),
            Some(format!("journal_mode remained {mode}")),
        ));
    }
    Ok(())
}

fn prepare_existing_db_for_atomic_replace(db_path: &Path) -> Result<(), DbError> {
    if db_path.exists()
        && has_valid_sqlite_header(db_path)
        && let Ok(conn) = Connection::open(db_path)
    {
        let _ = conn.execute_batch(
            "PRAGMA busy_timeout = 200;
             PRAGMA wal_checkpoint(TRUNCATE);
             PRAGMA journal_mode = DELETE;",
        );
        let _ = conn.close();
    }
    for suffix in ["-wal", "-shm", "-journal"] {
        let mut s = db_path.as_os_str().to_os_string();
        s.push(suffix);
        let sidecar = PathBuf::from(s);
        match fs::remove_file(&sidecar) {
            Ok(()) => {}
            Err(err) if err.kind() == std::io::ErrorKind::NotFound => {}
            Err(err) => return Err(DbError::Io(err)),
        }
    }
    Ok(())
}

fn is_existing_projection_db_intact(db_path: &Path) -> bool {
    if !has_valid_sqlite_header(db_path) {
        return false;
    }
    let Ok(conn) = Connection::open_with_flags(
        db_path,
        rusqlite::OpenFlags::SQLITE_OPEN_READ_ONLY | rusqlite::OpenFlags::SQLITE_OPEN_NO_MUTEX,
    ) else {
        return false;
    };
    let _ = conn.busy_timeout(std::time::Duration::from_millis(5000));
    conn.query_row("PRAGMA quick_check(1);", [], |r| r.get::<_, String>(0))
        .ok()
        .is_some_and(|v| v == "ok")
}

fn is_plain_file(path: &Path) -> bool {
    fs::symlink_metadata(path).is_ok_and(|meta| meta.is_file())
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

fn configure_temp_rebuild_connection(conn: &Connection) -> Result<(), rusqlite::Error> {
    conn.execute_batch(
        "PRAGMA journal_mode = DELETE;
         PRAGMA synchronous = FULL;
         PRAGMA busy_timeout = 5000;
         PRAGMA cache_size = -1024;
         PRAGMA mmap_size = 0;
         PRAGMA temp_store = FILE;",
    )
}

fn sibling_temp_db_path(db_path: &Path) -> PathBuf {
    let file_name = db_path
        .file_name()
        .and_then(|n| n.to_str())
        .unwrap_or("projection.db");
    let temp_name = format!(
        "{file_name}.rebuild.{}.{}.tmp",
        std::process::id(),
        uuid::Uuid::new_v4()
    );
    match db_path.parent() {
        Some(parent) => parent.join(temp_name),
        None => PathBuf::from(temp_name),
    }
}

struct TempDbCleanupGuard {
    path: PathBuf,
    armed: bool,
}

impl TempDbCleanupGuard {
    fn new(path: PathBuf) -> Self {
        Self { path, armed: true }
    }

    fn disarm(&mut self) {
        self.armed = false;
    }
}

impl Drop for TempDbCleanupGuard {
    fn drop(&mut self) {
        if self.armed {
            let _ = remove_temp_db_files(&self.path);
        }
    }
}

fn remove_temp_db_files(db_path: &Path) -> Result<(), DbError> {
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
    fn unchanged_snapshot_writes_nothing_and_changed_project_keeps_snapshot_order() {
        let dir = temp_dir("unchanged");
        let writer = ProjectionWriter::for_data_dir(&dir);
        let sha = "4444444444444444444444444444444444444444";
        let project = |id: &str| {
            let repo = format!("/tmp/repo-{id}");
            let mut project = sample_snapshot(id, &repo, "/tmp/wt", sha)["projects"][0].clone();
            for (list, key, value) in [("runs", "run", "run-0"), ("cards", "key", "card:0")] {
                let mut second = project["board"][list][0].clone();
                second[key] = json!(value);
                project["board"][list]
                    .as_array_mut()
                    .expect("list")
                    .push(second);
            }
            project
        };
        let mut snap = sample_snapshot("proj-c", "/tmp/repo-c", "/tmp/wt", sha);
        snap["projects"] = json!([project("proj-c"), project("proj-a"), project("proj-b")]);

        writer.apply_snapshot_value(&snap).expect("first apply");
        let first = fs::read(writer.db_path()).expect("read after first apply");
        let report = writer.apply_snapshot_value(&snap).expect("same apply");
        assert!(!report.rebuilt);
        assert_eq!(report.committed_projects, 3);
        assert_eq!(
            fs::read(writer.db_path()).expect("read after same apply"),
            first
        );

        let conn = Connection::open(writer.db_path()).expect("open");
        let validated = parse_and_validate_snapshot(&snap).expect("validate");
        apply_validated_snapshot(&conn, &validated).expect("same apply on one connection");
        let changes: i64 = conn
            .query_row("SELECT total_changes()", [], |r| r.get(0))
            .expect("total changes");
        assert_eq!(changes, 0);

        let rows = |sql: &str| -> Vec<String> {
            let mut stmt = conn.prepare(sql).expect("prepare");
            stmt.query_map([], |r| r.get(0))
                .expect("query")
                .collect::<Result<_, _>>()
                .expect("rows")
        };
        let others = "SELECT 'run ' || rowid || project || run FROM runs WHERE project <> 'proj-a'
             UNION ALL SELECT 'card ' || rowid || project || key FROM cards WHERE project <> 'proj-a'";
        let others_before = rows(others);

        let changed = &mut snap["projects"][1];
        changed["kit"]["version"] = json!("2.0.0");
        changed["board"]["runs"]
            .as_array_mut()
            .expect("runs")
            .reverse();
        changed["board"]["cards"][0]["title"] = json!("T2");
        changed["board"]["control"] = json!({ "hold": "pause" });
        writer.apply_snapshot_value(&snap).expect("changed apply");

        assert_eq!(rows(others), others_before);
        assert_eq!(
            rows("SELECT id FROM projects ORDER BY rowid"),
            ["proj-c", "proj-a", "proj-b"]
        );
        assert_eq!(
            rows("SELECT kit_json FROM projects WHERE id = 'proj-a'"),
            [r#"{"version":"2.0.0"}"#]
        );
        assert_eq!(
            rows("SELECT run FROM runs WHERE project = 'proj-a' ORDER BY rowid"),
            ["run-0", "run-1"]
        );
        assert_eq!(
            rows("SELECT title FROM cards WHERE project = 'proj-a' ORDER BY rowid"),
            ["T2", "T1"]
        );
        assert!(rows("SELECT v FROM meta WHERE k = 'project_board:proj-a'")[0].contains("pause"));

        let _ = fs::remove_dir_all(&dir);
    }

    #[test]
    fn reorder_only_updates_project_order_without_rewriting_runs_or_cards() {
        let dir = temp_dir("reorder-only");
        let writer = ProjectionWriter::for_data_dir(&dir);
        let sha = "5555555555555555555555555555555555555555";
        let project = |id: &str| {
            let repo = format!("/tmp/repo-{id}");
            sample_snapshot(id, &repo, "/tmp/wt", sha)["projects"][0].clone()
        };
        let mut snap = sample_snapshot("proj-c", "/tmp/repo-c", "/tmp/wt", sha);
        let proj_c = project("proj-c");
        let proj_a = project("proj-a");
        let proj_b = project("proj-b");
        snap["projects"] = json!([proj_c.clone(), proj_a.clone(), proj_b.clone()]);
        writer.apply_snapshot_value(&snap).expect("first apply");

        let conn = Connection::open(writer.db_path()).expect("open");
        let rows = |sql: &str| -> Vec<String> {
            let mut stmt = conn.prepare(sql).expect("prepare");
            stmt.query_map([], |r| r.get(0))
                .expect("query")
                .collect::<Result<_, _>>()
                .expect("rows")
        };
        let child_rowids_sql = "SELECT 'run ' || rowid || project || run FROM runs
             UNION ALL SELECT 'card ' || rowid || project || key FROM cards";
        let children_before = rows(child_rowids_sql);

        snap["projects"] = json!([proj_b, proj_c, proj_a]);
        let report = writer.apply_snapshot_value(&snap).expect("reorder apply");
        assert!(!report.rebuilt);
        assert_eq!(report.committed_projects, 3);
        assert_eq!(rows(child_rowids_sql), children_before);
        assert_eq!(
            rows("SELECT id FROM projects ORDER BY rowid"),
            ["proj-b", "proj-c", "proj-a"]
        );
        assert_eq!(
            rows("SELECT v FROM meta WHERE k = 'project_order_json'"),
            [r#"["proj-b","proj-c","proj-a"]"#]
        );

        let _ = fs::remove_dir_all(&dir);
    }

    #[test]
    fn invalid_stored_column_types_are_rewritten_and_non_decode_errors_propagate() {
        let dir = temp_dir("decode-fallback");
        let writer = ProjectionWriter::for_data_dir(&dir);
        let sha = "6666666666666666666666666666666666666666";
        let snap = sample_snapshot("proj-fix", "/tmp/repo-fix", "/tmp/wt", sha);
        writer.apply_snapshot_value(&snap).expect("initial apply");

        let conn = Connection::open(writer.db_path()).expect("open");
        conn.execute(
            "UPDATE runs SET row_json = X'0001' WHERE project = 'proj-fix'",
            [],
        )
        .expect("corrupt run row_json type");
        conn.execute(
            "UPDATE cards SET title = X'0002' WHERE project = 'proj-fix'",
            [],
        )
        .expect("corrupt card title type");
        conn.execute(
            "UPDATE projects SET kit_json = NULL WHERE id = 'proj-fix'",
            [],
        )
        .expect("null kit_json");
        conn.execute("UPDATE meta SET v = X'0003' WHERE k = 'state_root'", [])
            .expect("corrupt meta value type");

        let report = writer.apply_snapshot_value(&snap).expect("repair apply");
        assert!(!report.rebuilt);
        assert_eq!(report.committed_projects, 1);
        let row_json: String = conn
            .query_row(
                "SELECT row_json FROM runs WHERE project = 'proj-fix'",
                [],
                |r| r.get(0),
            )
            .expect("repaired row_json");
        assert!(row_json.contains("run-1"));
        let title: String = conn
            .query_row(
                "SELECT title FROM cards WHERE project = 'proj-fix'",
                [],
                |r| r.get(0),
            )
            .expect("repaired title");
        assert_eq!(title, "T1");
        let kit_json: String = conn
            .query_row(
                "SELECT kit_json FROM projects WHERE id = 'proj-fix'",
                [],
                |r| r.get(0),
            )
            .expect("repaired kit_json");
        assert_eq!(kit_json, r#"{"version":"1.0.0"}"#);
        let state_root: String = conn
            .query_row("SELECT v FROM meta WHERE k = 'state_root'", [], |r| {
                r.get(0)
            })
            .expect("repaired state_root");
        assert_eq!(state_root, "/tmp/state");

        let decode_err = || {
            rusqlite::Error::InvalidColumnType(
                0,
                "row_json".to_string(),
                rusqlite::types::Type::Blob,
            )
        };
        assert!(read_or_rewrite::<bool>(&conn, Err(decode_err())).is_err());

        conn.execute_batch("BEGIN IMMEDIATE;").expect("begin tx");
        assert!(!read_or_rewrite::<bool>(&conn, Err(decode_err())).expect("decode err in tx"));
        let corrupt_err = rusqlite::Error::SqliteFailure(
            rusqlite::ffi::Error::new(rusqlite::ffi::SQLITE_CORRUPT),
            Some("corrupt".to_string()),
        );
        assert!(read_or_rewrite::<bool>(&conn, Err(corrupt_err)).is_err());
        conn.execute_batch("ROLLBACK;").expect("rollback");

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

    #[test]
    fn rejects_invalid_and_missing_working_worktrees_preserving_prior_state() {
        let dir = temp_dir("invalid-wt");
        let writer = ProjectionWriter::for_data_dir(&dir);
        let reader = ProjectionReader::for_data_dir(&dir);
        let sha = "1234567890abcdef1234567890abcdef12345678";
        let initial = writer
            .apply_snapshot_value(&sample_snapshot(
                "proj-w",
                "/tmp/repo-w",
                "/tmp/wt-good",
                sha,
            ))
            .expect("initial apply");
        assert!(initial.is_complete());
        assert_eq!(initial.committed_projects, 1);

        let relative_wt = sample_snapshot("proj-w", "/tmp/repo-w", "relative/wt", sha);
        let report_rel = writer
            .apply_snapshot_value(&relative_wt)
            .expect("apply with relative wt");
        assert!(!report_rel.is_complete());
        assert_eq!(report_rel.committed_projects, 0);
        assert!(!report_rel.validation_errors.is_empty());

        let mut missing_working = sample_snapshot("proj-w", "/tmp/repo-w", "/tmp/wt-good", sha);
        missing_working["projects"][0]["board"]["runs"][0]["card_state"] = json!("WORKING");
        missing_working["projects"][0]["board"]["runs"][0]["worktree"] = Value::Null;
        let report_missing = writer
            .apply_snapshot_value(&missing_working)
            .expect("apply with missing WORKING wt");
        assert!(!report_missing.is_complete());
        assert_eq!(report_missing.committed_projects, 0);
        assert!(!report_missing.validation_errors.is_empty());

        let state = reader.build_af_state_json(None);
        assert_eq!(state["runs"][0]["worktree"], "/tmp/wt-good");
        let _ = fs::remove_dir_all(&dir);
    }

    #[test]
    fn skips_duplicate_project_ids_and_reports_project_errors() {
        let dir = temp_dir("dup-and-err");
        let writer = ProjectionWriter::for_data_dir(&dir);
        let reader = ProjectionReader::for_data_dir(&dir);
        let sha = "abcdef1234567890abcdef1234567890abcdef12";

        let mut dup_snap = sample_snapshot("proj-dup", "/tmp/repo-1", "/tmp/wt-1", sha);
        let second = dup_snap["projects"][0].clone();
        dup_snap["projects"]
            .as_array_mut()
            .expect("projects")
            .push(second);
        let dup_report = writer
            .apply_snapshot_value(&dup_snap)
            .expect("apply duplicate project ids");
        assert!(!dup_report.is_complete());
        assert_eq!(dup_report.committed_projects, 0);
        assert!(
            dup_report
                .validation_errors
                .iter()
                .any(|e| e.contains("Duplicate snapshot project id 'proj-dup'"))
        );
        let state = reader.build_af_state_json(None);
        assert_eq!(state["projects"].as_array().map(Vec::len), Some(0));

        let err_snap = json!({
            "schema": "af-board/1",
            "state_root": "/tmp/state",
            "global": { "hold": null, "roles": [] },
            "self": { "version": "0.1.0" },
            "projects": [
                { "id": "proj-err", "path": "/tmp/repo-err", "error": "af board failed" }
            ]
        });
        let err_report = writer
            .apply_snapshot_value(&err_snap)
            .expect("apply project error");
        assert!(!err_report.is_complete());
        assert_eq!(err_report.project_errors.len(), 1);
        let _ = fs::remove_dir_all(&dir);
    }

    #[test]
    fn atomic_rebuild_under_concurrent_readers_never_returns_error_or_fail_open() {
        use std::sync::Arc;
        use std::sync::atomic::{AtomicBool, Ordering};

        let dir = temp_dir("atomic-concurrent");
        let writer = ProjectionWriter::for_data_dir(&dir);
        let sha = "fedcba9876543210fedcba9876543210fedcba98";
        let snap = sample_snapshot("proj-live", "/tmp/repo-live", "/tmp/wt-live", sha);
        let init = writer.apply_snapshot_value(&snap).expect("initial write");
        assert!(init.is_complete());

        let stop = Arc::new(AtomicBool::new(false));
        let reader_dir = dir.clone();
        let reader_stop = Arc::clone(&stop);
        let expected_sha = sha.to_string();
        let reader_thread = std::thread::spawn(move || {
            let reader = ProjectionReader::for_data_dir(&reader_dir);
            let mut reads = 0usize;
            while !reader_stop.load(Ordering::Relaxed) || reads < 50 {
                let res =
                    reader.lookup_pr_commit_sha("proj-live", Some("/tmp/repo-live"), Some("run-1"));
                assert_eq!(
                    res.expect("concurrent reader must not fail"),
                    ProjectionPrShaLookup::Found(expected_sha.clone()),
                    "concurrent rebuild must never fail open to ProjectionUnavailable"
                );
                reads += 1;
            }
            reads
        });

        let validated = parse_and_validate_snapshot(&snap).expect("validate");
        for _ in 0..25 {
            writer
                .rebuild_and_apply_atomically(&validated)
                .expect("atomic rebuild");
        }
        stop.store(true, Ordering::Relaxed);
        let total_reads = reader_thread.join().expect("reader thread");
        assert!(total_reads >= 50);
        assert!(
            !dir.join("projection.db-wal").exists() && !dir.join("projection.db-shm").exists(),
            "steady-state and rebuilt projection.db must not leave WAL/SHM sidecars"
        );
        let _ = fs::remove_dir_all(&dir);
    }

    #[test]
    fn rebuild_clears_active_wal_with_open_reader_and_stale_journal_without_replay() {
        let dir = temp_dir("wal-sidecar-recovery");
        let db_path = dir.join("projection.db");
        let wal_path = dir.join("projection.db-wal");
        let shm_path = dir.join("projection.db-shm");
        let journal_path = dir.join("projection.db-journal");

        {
            let legacy_conn = Connection::open(&db_path).expect("open legacy db");
            legacy_conn
                .execute_batch(
                    "PRAGMA journal_mode = WAL;
                     PRAGMA wal_autocheckpoint = 0;
                     CREATE TABLE projects (id TEXT PRIMARY KEY, path TEXT, kit_json TEXT);
                     CREATE TABLE meta (k TEXT PRIMARY KEY, v TEXT);
                     INSERT INTO projects (id, path, kit_json) VALUES ('proj-legacy', '/tmp/legacy', NULL);
                     INSERT INTO meta (k, v) VALUES ('board_schema', 'af-board/1');",
                )
                .expect("seed legacy WAL db");

            let old_reader =
                Connection::open_with_flags(&db_path, rusqlite::OpenFlags::SQLITE_OPEN_READ_ONLY)
                    .expect("open legacy reader");
            old_reader
                .execute_batch("BEGIN;")
                .expect("begin reader snapshot");
            let legacy_count: i64 = old_reader
                .query_row("SELECT count(*) FROM projects", [], |r| r.get(0))
                .expect("legacy reader select");
            assert_eq!(legacy_count, 1);

            legacy_conn
                .execute(
                    "INSERT INTO projects (id, path, kit_json) VALUES ('proj-stale-wal', '/tmp/stale', NULL)",
                    [],
                )
                .expect("write uncheckpointed WAL frame");
            drop(legacy_conn);

            assert!(
                wal_path.exists() && fs::metadata(&wal_path).expect("wal meta").len() > 0,
                "precondition: non-empty projection.db-wal must exist before rebuild"
            );

            let writer = ProjectionWriter::for_data_dir(&dir);
            let fresh_sha = "1234567890abcdef1234567890abcdef12345678";
            let fresh_snap =
                sample_snapshot("proj-fresh", "/tmp/repo-fresh", "/tmp/wt-fresh", fresh_sha);
            let report = writer
                .apply_snapshot_value(&fresh_snap)
                .expect("rebuild over legacy WAL DB");
            assert!(report.rebuilt);
            assert!(report.is_complete());

            assert!(
                !wal_path.exists(),
                "stale projection.db-wal must be removed"
            );
            assert!(
                !shm_path.exists(),
                "stale projection.db-shm must be removed"
            );
            assert!(
                !journal_path.exists(),
                "stale projection.db-journal must be removed"
            );

            let reader = ProjectionReader::for_data_dir(&dir);
            assert!(reader.is_initialized());
            assert_eq!(
                reader
                    .lookup_pr_commit_sha("proj-fresh", Some("/tmp/repo-fresh"), Some("run-1"))
                    .expect("new reader must not fail or replay stale WAL"),
                ProjectionPrShaLookup::Found(fresh_sha.to_string())
            );
            let state = reader.build_af_state_json(None);
            let projects = state["projects"].as_array().expect("projects array");
            assert_eq!(projects.len(), 1);
            assert_eq!(projects[0]["id"], "proj-fresh");

            let old_still_ok: i64 = old_reader
                .query_row("SELECT count(*) FROM projects", [], |r| r.get(0))
                .expect("open POSIX reader FD on old inode remains valid");
            assert_eq!(old_still_ok, 1);

            let fresh_sha_2 = "abcdef1234567890abcdef1234567890abcdef12";
            let fresh_snap_2 = sample_snapshot(
                "proj-fresh",
                "/tmp/repo-fresh",
                "/tmp/wt-fresh",
                fresh_sha_2,
            );
            let steady_report = writer
                .apply_snapshot_value(&fresh_snap_2)
                .expect("steady-state update");
            assert!(!steady_report.rebuilt);
            assert!(
                !wal_path.exists() && !shm_path.exists(),
                "steady-state update must stay in DELETE mode with no WAL/SHM sidecars"
            );
            assert_eq!(
                reader
                    .lookup_pr_commit_sha("proj-fresh", Some("/tmp/repo-fresh"), Some("run-1"))
                    .expect("reader after steady update"),
                ProjectionPrShaLookup::Found(fresh_sha_2.to_string())
            );
            drop(old_reader);
        }

        fs::write(&db_path, b"corrupt-db-bytes").expect("corrupt main db");
        let mut fake_journal = vec![0u8; 512];
        fake_journal[..8].copy_from_slice(&[0xd9, 0xd5, 0x05, 0xf9, 0x20, 0xa1, 0x63, 0xd7]);
        fs::write(&journal_path, &fake_journal).expect("seed stale hot journal");

        let writer = ProjectionWriter::for_data_dir(&dir);
        let recovered_sha = "9999999999abcdef9999999999abcdef99999999";
        let recovered_snap = sample_snapshot(
            "proj-recovered",
            "/tmp/repo-recovered",
            "/tmp/wt-recovered",
            recovered_sha,
        );
        let rec_report = writer
            .apply_snapshot_value(&recovered_snap)
            .expect("rebuild over corrupt db with stale journal");
        assert!(rec_report.rebuilt);
        assert!(!journal_path.exists(), "stale hot journal must be removed");

        let reader = ProjectionReader::for_data_dir(&dir);
        assert_eq!(
            reader
                .lookup_pr_commit_sha("proj-recovered", Some("/tmp/repo-recovered"), Some("run-1"))
                .expect("read-only reader must not hit readonly-database error from stale journal"),
            ProjectionPrShaLookup::Found(recovered_sha.to_string())
        );

        let _ = fs::remove_dir_all(&dir);
    }

    #[test]
    fn apply_snapshot_without_corrupt_rebuild_refuses_corrupt_existing_db() {
        let dir = temp_dir("strict-corrupt-refuse");
        let db_path = dir.join("projection.db");
        let corrupt_bytes = b"not-a-valid-sqlite-database".to_vec();
        fs::write(&db_path, &corrupt_bytes).expect("write corrupt db");

        let writer = ProjectionWriter::for_data_dir(&dir);
        let snap = sample_snapshot(
            "proj-strict",
            "/tmp/repo-strict",
            "/tmp/wt-strict",
            "1111111111111111111111111111111111111111",
        );
        let err = writer
            .apply_snapshot_json_without_corrupt_rebuild(&snap.to_string())
            .expect_err("must refuse auto-rebuild of corrupt db");
        assert!(
            err.to_string().contains("corrupt_projection_db"),
            "unexpected error: {err}"
        );
        assert_eq!(
            fs::read(&db_path).expect("read corrupt db after refusal"),
            corrupt_bytes,
            "corrupt db bytes must remain untouched"
        );
        let _ = fs::remove_dir_all(&dir);
    }

    #[test]
    fn apply_snapshot_without_corrupt_rebuild_refuses_valid_header_with_corrupt_cards_page() {
        let dir = temp_dir("strict-corrupt-cards-page");
        let db_path = dir.join("projection.db");
        let writer = ProjectionWriter::for_data_dir(&dir);
        let snap = sample_snapshot(
            "proj-strict-cards",
            "/tmp/repo-strict-cards",
            "/tmp/wt-strict-cards",
            "1111111111111111111111111111111111111111",
        );
        writer
            .apply_snapshot_json(&snap.to_string())
            .expect("seed valid projection db");

        let mut bytes = fs::read(&db_path).expect("read seeded projection db");
        assert!(bytes.starts_with(b"SQLite format 3\0"));
        let needle = b"proj-strict-cards";
        let pos = bytes
            .windows(needle.len())
            .rposition(|w| w == needle)
            .expect("cards payload present in db");
        assert!(pos >= 4096, "cards page must be past sqlite header page");
        let page_start = (pos / 4096) * 4096;
        for b in &mut bytes[page_start..page_start + 4096] {
            *b = 0xFF;
        }
        fs::write(&db_path, &bytes).expect("write corrupt cards page");

        let err = writer
            .apply_snapshot_json_without_corrupt_rebuild(&snap.to_string())
            .expect_err("must refuse rebuild on corrupt cards page");
        assert!(
            err.to_string().contains("corrupt_projection_db"),
            "unexpected error: {err}"
        );
        assert_eq!(
            fs::read(&db_path).expect("read db after refusal"),
            bytes,
            "corrupt cards page bytes must remain untouched"
        );
        let _ = fs::remove_dir_all(&dir);
    }

    #[test]
    fn apply_snapshot_without_corrupt_rebuild_rebuilds_intact_db_on_schema_mismatch() {
        let dir = temp_dir("strict-schema-mismatch");
        let db_path = dir.join("projection.db");
        {
            let conn = Connection::open(&db_path).expect("open old schema projection db");
            conn.execute_batch(
                "CREATE TABLE projects (id TEXT PRIMARY KEY, path TEXT, kit_json TEXT);
                 CREATE TABLE runs (project TEXT, run TEXT, origin TEXT, card_state TEXT, desired TEXT, row_json TEXT, PRIMARY KEY (project, run));
                 CREATE TABLE cards (project TEXT, key TEXT, origin TEXT, title TEXT, provider TEXT, host TEXT, request_id TEXT, run TEXT, card_state TEXT, PRIMARY KEY (project, key));
                 CREATE TABLE meta (k TEXT PRIMARY KEY, v TEXT);
                 INSERT INTO meta (k, v) VALUES ('board_schema', 'af-board/0');
                 INSERT INTO meta (k, v) VALUES ('schema_version', '0');",
            )
            .expect("seed intact db missing cards.exec_args_json");
            let quick: String = conn
                .query_row("PRAGMA quick_check(1);", [], |r| r.get(0))
                .expect("quick_check on old schema db");
            assert_eq!(quick, "ok");
            assert!(
                !has_valid_schema(&conn),
                "db missing cards.exec_args_json must fail schema check"
            );
        }

        let writer = ProjectionWriter::for_data_dir(&dir);
        let sha = "2222222222222222222222222222222222222222";
        let snap = sample_snapshot("proj-schema-upgrade", "/tmp/repo-up", "/tmp/wt-up", sha);
        let report = writer
            .apply_snapshot_json_without_corrupt_rebuild(&snap.to_string())
            .expect("intact db with schema mismatch must rebuild instead of failing as corrupt");
        assert!(report.rebuilt);
        assert_eq!(report.committed_projects, 1);
        assert!(report.is_complete());

        {
            let conn = Connection::open(&db_path).expect("reopen rebuilt projection db");
            assert!(has_valid_schema(&conn));
            let board_schema: String = conn
                .query_row("SELECT v FROM meta WHERE k = 'board_schema'", [], |r| {
                    r.get(0)
                })
                .expect("read board_schema after rebuild");
            assert_eq!(board_schema, BOARD_SCHEMA_V1);
            let stale_version: Option<String> = conn
                .query_row("SELECT v FROM meta WHERE k = 'schema_version'", [], |r| {
                    r.get(0)
                })
                .optional()
                .expect("query stale schema_version");
            assert_eq!(stale_version, None);

            conn.execute(
                "INSERT OR REPLACE INTO meta (k, v) VALUES ('board_schema', 'af-board/0')",
                [],
            )
            .expect("set mismatched board_schema metadata on valid-DDL db");
        }

        let sha2 = "3333333333333333333333333333333333333333";
        let snap2 = sample_snapshot("proj-schema-upgrade", "/tmp/repo-up", "/tmp/wt-up", sha2);
        let steady_report = writer
            .apply_snapshot_json_without_corrupt_rebuild(&snap2.to_string())
            .expect("valid-DDL db with mismatched board_schema updates in place");
        assert!(!steady_report.rebuilt);
        assert_eq!(steady_report.committed_projects, 1);

        let conn = Connection::open(&db_path).expect("reopen updated projection db");
        let updated_schema: String = conn
            .query_row("SELECT v FROM meta WHERE k = 'board_schema'", [], |r| {
                r.get(0)
            })
            .expect("read board_schema after in-place update");
        assert_eq!(updated_schema, BOARD_SCHEMA_V1);
        let reader = ProjectionReader::for_data_dir(&dir);
        assert_eq!(
            reader
                .lookup_pr_commit_sha("proj-schema-upgrade", Some("/tmp/repo-up"), Some("run-1"))
                .expect("reader after schema upgrade"),
            ProjectionPrShaLookup::Found(sha2.to_string())
        );
        let _ = fs::remove_dir_all(&dir);
    }
}
