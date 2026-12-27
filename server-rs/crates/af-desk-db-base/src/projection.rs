use std::collections::HashMap;
use std::fs;
use std::io::ErrorKind;
use std::path::Path;
use std::time::Duration;

use rusqlite::{Connection, OpenFlags, OptionalExtension};
use serde_json::{Value, json};

use af_desk_db_core::DbError;
use af_desk_db_core::is_valid_qa_commit_sha;

#[derive(Debug, Clone, PartialEq, Eq)]
pub enum ProjectionPrShaLookup {
    ProjectionUnavailable,
    Found(String),
    NoPrForRun,
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct ProjectedRunCompletion {
    pub completed: bool,
    pub state: Option<String>,
}

#[derive(Debug, Clone, Default)]
pub struct ProjectedRunCompletionMap {
    by_project_and_run: HashMap<(String, String), ProjectedRunCompletion>,
    projection_projects: Vec<(String, String)>,
}

impl ProjectedRunCompletionMap {
    pub fn lookup(
        &self,
        project_id: Option<&str>,
        project_path: Option<&str>,
        af_run: &str,
    ) -> Option<&ProjectedRunCompletion> {
        let run_key = af_run.trim();
        if run_key.is_empty() {
            return None;
        }
        let mut candidate_ids: Vec<&str> = Vec::new();
        if let Some(pid) = project_id.map(str::trim).filter(|s| !s.is_empty()) {
            candidate_ids.push(pid);
        }
        if let Some(raw_path) = project_path.map(str::trim).filter(|s| !s.is_empty()) {
            let canonical_target = fs::canonicalize(raw_path).ok();
            for (proj_id, proj_path) in &self.projection_projects {
                let path_matches = proj_path == raw_path
                    || canonical_target.as_ref().is_some_and(|target| {
                        fs::canonicalize(proj_path)
                            .ok()
                            .is_some_and(|cand| &cand == target)
                    });
                if path_matches && !candidate_ids.contains(&proj_id.as_str()) {
                    candidate_ids.push(proj_id.as_str());
                }
            }
        }
        for cand_pid in candidate_ids {
            if let Some(entry) = self
                .by_project_and_run
                .get(&(cand_pid.to_string(), run_key.to_string()))
            {
                return Some(entry);
            }
        }
        None
    }
}

#[derive(Debug, Clone)]
pub struct ProjectedNeedsYouRun {
    pub project: String,
    pub card_key: String,
    pub title: Option<String>,
    pub request_id: Option<String>,
    pub run: Option<String>,
    pub row_json: Option<Value>,
}

#[derive(Debug, Clone)]
pub struct ProjectionReader {
    db_path: std::path::PathBuf,
}

impl ProjectionReader {
    pub fn for_data_dir(data_dir: &Path) -> Self {
        Self {
            db_path: data_dir.join("projection.db"),
        }
    }

    fn try_open_readonly(&self) -> Result<Option<Connection>, DbError> {
        let meta = match fs::symlink_metadata(&self.db_path) {
            Ok(meta) if meta.is_symlink() => fs::metadata(&self.db_path)?,
            Ok(meta) => meta,
            Err(err) if err.kind() == ErrorKind::NotFound => return Ok(None),
            Err(err) => return Err(err.into()),
        };
        if !meta.is_file() {
            return Err(DbError::Io(std::io::Error::other(
                "projection.db is not a file",
            )));
        }
        let flags = OpenFlags::SQLITE_OPEN_READ_ONLY | OpenFlags::SQLITE_OPEN_NO_MUTEX;
        let conn = Connection::open_with_flags(&self.db_path, flags)?;
        conn.busy_timeout(Duration::from_millis(5000))?;
        Ok(Some(conn))
    }

    pub fn open_readonly(&self) -> Option<Connection> {
        self.try_open_readonly().ok().flatten()
    }

    pub fn is_initialized(&self) -> bool {
        let Some(conn) = self.open_readonly() else {
            return false;
        };
        require_projection_tables(&conn, true).is_ok()
    }

    pub fn registered_projects(&self) -> Result<Option<Vec<(String, String)>>, DbError> {
        let Some(conn) = self.try_open_readonly()? else {
            return Ok(None);
        };
        let tx = conn.unchecked_transaction()?;
        require_projection_tables(&tx, true)?;
        tx.prepare(SELECT_PROJECTS)?;
        tx.prepare(SELECT_RUNS)?;
        tx.prepare(SELECT_CARDS)?;
        let order = read_project_order(&tx)?;
        let mut stmt = tx.prepare("SELECT id, path FROM projects ORDER BY rowid")?;
        let mut rows = stmt
            .query_map([], |r| Ok((r.get(0)?, r.get(1)?)))?
            .collect::<Result<Vec<(String, String)>, _>>()?;
        if !order.is_empty() {
            rows.sort_by_key(|(id, _)| order.get(id).copied().unwrap_or(usize::MAX));
        }
        Ok(Some(rows))
    }

    pub fn projects_of_run(&self, run: &str) -> Result<Vec<String>, DbError> {
        let Some(conn) = self.try_open_readonly()? else {
            return Ok(Vec::new());
        };
        require_projection_tables(&conn, false)?;
        let mut stmt = conn.prepare("SELECT project FROM runs WHERE run = ?1 ORDER BY project")?;
        let projects = stmt
            .query_map([run], |r| r.get(0))?
            .collect::<Result<Vec<String>, _>>()?;
        Ok(projects)
    }

    pub fn read_run_completion_map(&self) -> ProjectedRunCompletionMap {
        let Some(conn) = self.open_readonly() else {
            return ProjectedRunCompletionMap::default();
        };
        let mut map = ProjectedRunCompletionMap::default();
        if has_table(&conn, "projects") {
            for (id, path, _) in read_projection_projects(&conn) {
                let proj_id = id.trim().to_string();
                let proj_path = path.trim().to_string();
                if !proj_id.is_empty() && !proj_path.is_empty() {
                    map.projection_projects.push((proj_id, proj_path));
                }
            }
        }
        if has_table(&conn, "runs") {
            for (_, project, run, _, desired, _) in read_projection_runs(&conn) {
                let proj_key = project.trim().to_string();
                let run_key = run.trim().to_string();
                if proj_key.is_empty() || run_key.is_empty() {
                    continue;
                }
                let desired_norm = desired.trim();
                let completed = desired_norm == "done";
                let state = non_empty_trimmed(desired_norm).map(ToString::to_string);
                map.by_project_and_run.insert(
                    (proj_key, run_key),
                    ProjectedRunCompletion { completed, state },
                );
            }
        }
        map
    }

    pub fn lookup_pr_commit_sha(
        &self,
        project_id: &str,
        project_path: Option<&str>,
        af_run: Option<&str>,
    ) -> Result<ProjectionPrShaLookup, DbError> {
        let Some(conn) = self.try_open_readonly()? else {
            return Ok(ProjectionPrShaLookup::ProjectionUnavailable);
        };
        require_projection_tables(&conn, false)?;

        let mut candidate_ids: Vec<String> = Vec::new();
        let mut push_unique = |id: String| {
            if !id.is_empty() && !candidate_ids.contains(&id) {
                candidate_ids.push(id);
            }
        };

        let trimmed_pid = project_id.trim();
        if !trimmed_pid.is_empty() {
            let pid_in_projects: Option<i64> = conn
                .query_row(
                    "SELECT 1 FROM projects WHERE id = ?1 LIMIT 1",
                    [trimmed_pid],
                    |r| r.get(0),
                )
                .optional()?;
            let board_key = format!("project_board:{trimmed_pid}");
            let pid_in_meta: Option<i64> = conn
                .query_row(
                    "SELECT 1 FROM meta WHERE k = ?1 LIMIT 1",
                    [&board_key],
                    |r| r.get(0),
                )
                .optional()?;
            if pid_in_projects.is_some() || pid_in_meta.is_some() {
                push_unique(trimmed_pid.to_string());
            }
        }

        if let Some(raw_path) = project_path.map(str::trim).filter(|p| !p.is_empty()) {
            let canonical_target = fs::canonicalize(raw_path).ok();
            let mut proj_stmt = conn.prepare("SELECT id, path FROM projects ORDER BY rowid ASC")?;
            let proj_rows = proj_stmt
                .query_map([], |r| Ok((r.get::<_, String>(0)?, r.get::<_, String>(1)?)))?
                .collect::<Result<Vec<_>, _>>()?;
            for (proj_id, proj_path) in proj_rows {
                let path_matches = proj_path == raw_path
                    || canonical_target.as_ref().is_some_and(|target| {
                        fs::canonicalize(&proj_path)
                            .ok()
                            .is_some_and(|cand| &cand == target)
                    });
                if path_matches {
                    push_unique(proj_id);
                }
            }
        }

        if candidate_ids.is_empty() {
            return Ok(ProjectionPrShaLookup::ProjectionUnavailable);
        }

        let Some(trimmed_run) = af_run.map(str::trim).filter(|s| !s.is_empty()) else {
            return Err(DbError::InvalidInput {
                code: "invalid_request",
                message: "afRun is required when project is tracked in af projection".to_string(),
            });
        };

        for proj_id in &candidate_ids {
            let board_key = format!("project_board:{proj_id}");
            let board_raw: Option<String> = conn
                .query_row(
                    "SELECT v FROM meta WHERE k = ?1 LIMIT 1",
                    [&board_key],
                    |r| r.get(0),
                )
                .optional()?;
            if let Some(raw) = board_raw {
                let board_val: Value = serde_json::from_str(&raw)?;
                if let Some(prs) = board_val.get("prs").and_then(Value::as_array) {
                    for pr in prs {
                        if pr.get("run").and_then(Value::as_str) == Some(trimmed_run)
                            && let Some(sha) = pr
                                .get("sha")
                                .and_then(Value::as_str)
                                .map(str::trim)
                                .filter(|s| is_valid_qa_commit_sha(s))
                        {
                            return Ok(ProjectionPrShaLookup::Found(sha.to_ascii_lowercase()));
                        }
                    }
                }
            }
        }

        Ok(ProjectionPrShaLookup::NoPrForRun)
    }

    pub fn list_needs_you_board_entries(&self) -> Vec<ProjectedNeedsYouRun> {
        self.board_entries(|card| card.card_state.as_deref() == Some("NEEDS_YOU"))
    }

    pub fn list_board_entries(&self) -> Vec<ProjectedNeedsYouRun> {
        self.board_entries(|_| true)
    }

    fn board_entries(&self, keep: impl Fn(&ProjectionCard) -> bool) -> Vec<ProjectedNeedsYouRun> {
        let Some(conn) = self.open_readonly() else {
            return Vec::new();
        };
        if require_projection_tables(&conn, true).is_err() {
            return Vec::new();
        }
        let cards_raw = read_projection_cards(&conn);
        let runs_raw = read_projection_runs(&conn);
        let mut runs_by_key: HashMap<(String, String), Value> = HashMap::new();
        for (_, project, run, _, _, row_json) in runs_raw {
            if let Ok(val) = serde_json::from_str::<Value>(&row_json) {
                runs_by_key.insert((project, run), val);
            }
        }
        let mut out = Vec::new();
        for card in cards_raw {
            if !keep(&card) {
                continue;
            }
            let row_json = card.run.as_ref().and_then(|run_id| {
                runs_by_key
                    .get(&(card.project.clone(), run_id.clone()))
                    .cloned()
            });
            out.push(ProjectedNeedsYouRun {
                project: card.project,
                card_key: card.key,
                title: card.title,
                request_id: card.request_id,
                run: card.run,
                row_json,
            });
        }
        out
    }

    pub fn lookup_run_board_json(
        &self,
        project_id: &str,
        run_id: &str,
        machine_state_root: Option<&str>,
    ) -> Option<Value> {
        let conn = self.open_readonly()?;
        if require_projection_tables(&conn, true).is_err() {
            return None;
        }
        let state_root = read_meta(&conn, "state_root");
        let board_meta = read_meta(&conn, &format!("project_board:{project_id}"))
            .and_then(|s| serde_json::from_str::<Value>(&s).ok());
        let proj_state_root = board_meta
            .as_ref()
            .and_then(|m| m.get("project"))
            .and_then(|p| p.get("state_root"))
            .and_then(Value::as_str)
            .or(state_root.as_deref());
        if state_roots_differ(proj_state_root, machine_state_root) {
            return None;
        }
        let raw: String = conn
            .query_row(
                "SELECT r.row_json \
                 FROM runs r \
                 JOIN cards c ON c.project = r.project AND c.run = r.run \
                 WHERE r.project = ?1 AND r.run = ?2 AND c.card_state = 'NEEDS_YOU' \
                 LIMIT 1",
                [project_id, run_id],
                |r| r.get(0),
            )
            .ok()?;
        serde_json::from_str::<Value>(&raw).ok()
    }

    pub fn work_board_snapshot_json(&self) -> Option<Value> {
        let conn = self.open_readonly()?;
        if require_projection_tables(&conn, true).is_err() {
            return None;
        }
        let projects_raw = read_projection_projects(&conn);
        let cards_raw = read_projection_cards(&conn);
        let runs_raw = read_projection_runs(&conn);
        let mut projects_json = Vec::with_capacity(projects_raw.len());
        for (id, path, _kit_json) in projects_raw {
            let board_meta = read_meta(&conn, &format!("project_board:{id}"))
                .and_then(|s| serde_json::from_str::<Value>(&s).ok());
            let requests = board_meta
                .as_ref()
                .and_then(|m| m.get("requests"))
                .and_then(Value::as_array)
                .cloned()
                .unwrap_or_default();
            let proj_cards: Vec<Value> = cards_raw
                .iter()
                .filter(|c| c.project == id)
                .map(|c| c.to_json(board_meta.as_ref()))
                .collect();
            let proj_runs: Vec<Value> = runs_raw
                .iter()
                .filter(|(_, p, _, _, _, _)| p == &id)
                .filter_map(|(_, _, _, _, _, rj)| serde_json::from_str(rj).ok())
                .collect();
            projects_json.push(json!({
                "id": id,
                "path": path,
                "cards": proj_cards,
                "runs": proj_runs,
                "requests": requests,
            }));
        }
        Some(json!({ "projects": projects_json }))
    }

    pub fn build_af_state_json(&self, machine_state_root: Option<&str>) -> Value {
        let Some(conn) = self.open_readonly() else {
            return empty_af_state(machine_state_root);
        };
        if require_projection_tables(&conn, true).is_err() {
            return empty_af_state(machine_state_root);
        }

        let state_root = read_meta(&conn, "state_root");
        let global_raw = read_meta(&conn, "global_json");
        let global_val: Option<Value> = global_raw
            .as_deref()
            .and_then(|s| serde_json::from_str(s).ok());
        let hold = global_val
            .as_ref()
            .and_then(|v| v.get("hold").cloned())
            .unwrap_or(Value::Null);
        let unregistered = global_val
            .as_ref()
            .and_then(|v| {
                v.get("unregistered_scopes")
                    .or_else(|| v.get("unregistered"))
                    .or_else(|| v.get("unregistered_live_scopes"))
                    .cloned()
            })
            .filter(|v| v.is_array());

        let order_map = read_project_order(&conn).unwrap_or_default();
        let mut projects_raw = read_projection_projects(&conn);
        if !order_map.is_empty() {
            projects_raw.sort_by_key(|(id, _, _)| order_map.get(id).copied().unwrap_or(usize::MAX));
        }

        let cards_raw = read_projection_cards(&conn);
        let runs_raw = read_projection_runs(&conn);

        let mut projects_json = Vec::with_capacity(projects_raw.len());
        let mut all_cards = Vec::with_capacity(cards_raw.len());
        let mut all_runs = Vec::with_capacity(runs_raw.len());

        for (_, project, run, _, _, row_json) in &runs_raw {
            let mut row_val: Value = serde_json::from_str(row_json).unwrap_or_else(|_| json!({}));
            if let Some(obj) = row_val.as_object_mut() {
                obj.entry("project".to_string())
                    .or_insert_with(|| Value::String(project.clone()));
                obj.entry("run".to_string())
                    .or_insert_with(|| Value::String(run.clone()));
            }
            all_runs.push(row_val);
        }

        let mut board_meta_cache: HashMap<String, Option<Value>> = HashMap::new();
        for (id, path, kit_json) in projects_raw {
            let board_meta = read_meta(&conn, &format!("project_board:{id}"))
                .and_then(|s| serde_json::from_str::<Value>(&s).ok());
            let proj_hold = board_meta
                .as_ref()
                .and_then(|m| m.get("control"))
                .and_then(|c| c.get("hold"))
                .cloned()
                .unwrap_or(Value::Null);
            let scope = board_meta
                .as_ref()
                .and_then(|m| m.get("scope"))
                .cloned()
                .unwrap_or(Value::Null);
            let prs = board_meta
                .as_ref()
                .and_then(|m| m.get("prs"))
                .and_then(|v| v.as_array())
                .cloned()
                .unwrap_or_default();
            let capacity = board_meta.as_ref().and_then(|m| m.get("capacity")).cloned();

            let proj_cards: Vec<Value> = cards_raw
                .iter()
                .filter(|c| c.project == id)
                .map(|c| c.to_json(board_meta.as_ref()))
                .collect();
            let proj_runs: Vec<Value> = runs_raw
                .iter()
                .filter(|(_, p, _, _, _, _)| p == &id)
                .filter_map(|(_, _, _, _, _, rj)| serde_json::from_str(rj).ok())
                .collect();

            let proj_state_root = board_meta
                .as_ref()
                .and_then(|m| m.get("project"))
                .and_then(|p| p.get("state_root"))
                .and_then(Value::as_str)
                .or(state_root.as_deref());
            let proj_mismatch = state_roots_differ(proj_state_root, machine_state_root);

            board_meta_cache.insert(id.clone(), board_meta);

            let kit_val: Value = kit_json
                .as_deref()
                .and_then(|s| serde_json::from_str(s).ok())
                .unwrap_or(Value::Null);

            let mut obj = serde_json::Map::new();
            obj.insert("id".to_string(), Value::String(id));
            obj.insert("path".to_string(), Value::String(path));
            obj.insert("kit".to_string(), kit_val);
            obj.insert("cards".to_string(), Value::Array(proj_cards));
            obj.insert("runs".to_string(), Value::Array(proj_runs));
            if !prs.is_empty() {
                obj.insert("prs".to_string(), Value::Array(prs));
            }
            if let Some(cap) = capacity
                && !cap.is_null()
            {
                obj.insert("capacity".to_string(), cap);
            }
            obj.insert("hold".to_string(), proj_hold);
            obj.insert("scope".to_string(), scope);
            obj.insert(
                "state_root_mismatch".to_string(),
                Value::Bool(proj_mismatch),
            );
            projects_json.push(Value::Object(obj));
        }

        for c in &cards_raw {
            let meta = board_meta_cache.get(&c.project).and_then(|m| m.as_ref());
            all_cards.push(c.to_json(meta));
        }

        let root_mismatch = state_roots_differ(state_root.as_deref(), machine_state_root);
        let root_warning = if root_mismatch {
            match (machine_state_root, state_root.as_deref()) {
                (Some(host), Some(af_root)) => Some(format!(
                    "Host state root ({host}) differs from af state root ({af_root})"
                )),
                _ => None,
            }
        } else {
            None
        };

        let mut root = serde_json::Map::new();
        root.insert(
            "state_root".to_string(),
            state_root.map(Value::String).unwrap_or(Value::Null),
        );
        root.insert(
            "host_state_root".to_string(),
            machine_state_root
                .map(|s| Value::String(s.to_string()))
                .unwrap_or(Value::Null),
        );
        root.insert(
            "state_root_mismatch".to_string(),
            Value::Bool(root_mismatch),
        );
        root.insert(
            "state_root_warning".to_string(),
            root_warning.map(Value::String).unwrap_or(Value::Null),
        );
        root.insert("hold".to_string(), hold);
        if let Some(unreg) = unregistered {
            root.insert("unregistered_scopes".to_string(), unreg);
        }
        root.insert("projects".to_string(), Value::Array(projects_json));
        root.insert("cards".to_string(), Value::Array(all_cards));
        root.insert("runs".to_string(), Value::Array(all_runs));
        Value::Object(root)
    }
}

fn normalize_state_root_for_compare(raw: &str) -> Option<String> {
    let trimmed = raw.trim();
    if trimmed.is_empty() {
        return None;
    }
    let stripped = trimmed.trim_end_matches('/');
    if stripped.is_empty() {
        Some("/".to_string())
    } else {
        Some(stripped.to_string())
    }
}

pub fn state_roots_differ(af_root: Option<&str>, host_root: Option<&str>) -> bool {
    match (
        af_root.and_then(normalize_state_root_for_compare),
        host_root.and_then(normalize_state_root_for_compare),
    ) {
        (Some(a), Some(b)) => a != b,
        _ => false,
    }
}

fn empty_af_state(machine_state_root: Option<&str>) -> Value {
    json!({
        "state_root": Value::Null,
        "host_state_root": machine_state_root,
        "state_root_mismatch": false,
        "state_root_warning": Value::Null,
        "hold": Value::Null,
        "projects": [],
        "cards": [],
        "runs": []
    })
}

fn require_projection_tables(conn: &Connection, require_cards: bool) -> Result<(), DbError> {
    let count: i64 = conn.query_row(
        "SELECT count(*) FROM sqlite_master WHERE type = 'table'
         AND (name IN ('projects', 'runs', 'meta') OR (?1 AND name = 'cards'))",
        [require_cards],
        |row| row.get(0),
    )?;
    let expected = if require_cards { 4 } else { 3 };
    if count != expected {
        return Err(DbError::Io(std::io::Error::other(
            "projection.db schema is incomplete",
        )));
    }
    Ok(())
}

fn try_read_meta(conn: &Connection, key: &str) -> rusqlite::Result<Option<String>> {
    conn.query_row("SELECT v FROM meta WHERE k = ?1", [key], |r| r.get(0))
        .optional()
}

fn read_meta(conn: &Connection, key: &str) -> Option<String> {
    try_read_meta(conn, key).ok().flatten()
}

fn read_project_order(conn: &Connection) -> Result<HashMap<String, usize>, DbError> {
    let mut map = HashMap::new();
    if let Some(raw) = try_read_meta(conn, "project_order_json")? {
        let list = serde_json::from_str::<Vec<String>>(&raw)?;
        for (idx, id) in list.into_iter().enumerate() {
            map.insert(id, idx);
        }
    }
    Ok(map)
}

const SELECT_PROJECTS: &str = "SELECT id, path, kit_json FROM projects ORDER BY rowid ASC";
const SELECT_RUNS: &str = "SELECT origin, project, run, card_state, desired, row_json FROM runs ORDER BY project ASC, run ASC";
const SELECT_CARDS: &str = "SELECT project, key, origin, title, provider, host, request_id, run, card_state, exec_args_json FROM cards ORDER BY project ASC, key ASC";

fn read_projection_projects(conn: &Connection) -> Vec<(String, String, Option<String>)> {
    let Ok(mut stmt) = conn.prepare(SELECT_PROJECTS) else {
        return Vec::new();
    };
    let Ok(rows) = stmt.query_map([], |r| Ok((r.get(0)?, r.get(1)?, r.get(2)?))) else {
        return Vec::new();
    };
    rows.flatten().collect()
}

fn read_projection_runs(
    conn: &Connection,
) -> Vec<(String, String, String, String, String, String)> {
    let Ok(mut stmt) = conn.prepare(SELECT_RUNS) else {
        return Vec::new();
    };
    let Ok(rows) = stmt.query_map([], |r| {
        Ok((
            r.get::<_, Option<String>>(0)?.unwrap_or_default(),
            r.get(1)?,
            r.get(2)?,
            r.get(3)?,
            r.get(4)?,
            r.get(5)?,
        ))
    }) else {
        return Vec::new();
    };
    rows.flatten().collect()
}

struct ProjectionCard {
    project: String,
    key: String,
    origin: Option<String>,
    title: Option<String>,
    provider: Option<String>,
    host: Option<String>,
    request_id: Option<String>,
    run: Option<String>,
    card_state: Option<String>,
    exec_args_json: Option<String>,
}

impl ProjectionCard {
    fn to_json(&self, board_meta: Option<&Value>) -> Value {
        let exec_args: Value = self
            .exec_args_json
            .as_deref()
            .and_then(|s| serde_json::from_str(s).ok())
            .unwrap_or(Value::Null);
        let req = self.request_id.as_deref().and_then(|rid| {
            board_meta?.get("requests")?.as_array()?.iter().find(|r| {
                r.get("request_id")
                    .or_else(|| r.get("id"))
                    .and_then(Value::as_str)
                    == Some(rid)
            })
        });
        let mut map = serde_json::Map::new();
        map.insert("project".to_string(), Value::String(self.project.clone()));
        map.insert("key".to_string(), Value::String(self.key.clone()));
        map.insert(
            "origin".to_string(),
            self.origin
                .clone()
                .map(Value::String)
                .unwrap_or(Value::Null),
        );
        map.insert(
            "title".to_string(),
            self.title.clone().map(Value::String).unwrap_or(Value::Null),
        );
        map.insert(
            "provider".to_string(),
            self.provider
                .clone()
                .map(Value::String)
                .unwrap_or(Value::Null),
        );
        map.insert(
            "host".to_string(),
            self.host.clone().map(Value::String).unwrap_or(Value::Null),
        );
        map.insert(
            "request_id".to_string(),
            self.request_id
                .clone()
                .map(Value::String)
                .unwrap_or(Value::Null),
        );
        map.insert(
            "run".to_string(),
            self.run.clone().map(Value::String).unwrap_or(Value::Null),
        );
        map.insert(
            "card_state".to_string(),
            self.card_state
                .clone()
                .map(Value::String)
                .unwrap_or(Value::Null),
        );
        map.insert("exec_args".to_string(), exec_args);
        if let Some(req_val) = req {
            if let Some(cleanup) = req_val.get("cleanup") {
                map.insert("cleanup".to_string(), cleanup.clone());
            }
            if let Some(refused) = req_val.get("refused") {
                map.insert("refused".to_string(), refused.clone());
            }
        }
        Value::Object(map)
    }
}

fn read_projection_cards(conn: &Connection) -> Vec<ProjectionCard> {
    let Ok(mut stmt) = conn.prepare(SELECT_CARDS) else {
        return Vec::new();
    };
    let Ok(rows) = stmt.query_map([], |r| {
        Ok(ProjectionCard {
            project: r.get(0)?,
            key: r.get(1)?,
            origin: r.get(2)?,
            title: r.get(3)?,
            provider: r.get(4)?,
            host: r.get(5)?,
            request_id: r.get(6)?,
            run: r.get(7)?,
            card_state: r.get(8)?,
            exec_args_json: r.get(9)?,
        })
    }) else {
        return Vec::new();
    };
    rows.flatten().collect()
}

fn has_table(conn: &Connection, table: &str) -> bool {
    conn.query_row(
        "SELECT 1 FROM sqlite_master WHERE type = 'table' AND name = ?1 LIMIT 1",
        [table],
        |r| r.get::<_, i64>(0),
    )
    .optional()
    .ok()
    .flatten()
    .is_some()
}

fn non_empty_trimmed(raw: &str) -> Option<&str> {
    let trimmed = raw.trim();
    (!trimmed.is_empty()).then_some(trimmed)
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::projection_writer::ProjectionWriter;

    fn temp_dir() -> std::path::PathBuf {
        let dir = std::env::temp_dir().join(format!("af-proj-reader-{}", uuid::Uuid::new_v4()));
        fs::create_dir_all(&dir).expect("create projection directory");
        dir
    }

    fn write_empty_projection(dir: &Path) {
        ProjectionWriter::for_data_dir(dir)
            .apply_snapshot_value(&json!({"schema": "af-board/1", "projects": []}))
            .expect("write empty projection");
    }

    #[test]
    fn registered_projects_distinguishes_missing_from_empty_projection() {
        let dir = temp_dir();
        let reader = ProjectionReader::for_data_dir(&dir);
        assert_eq!(reader.registered_projects().expect("missing"), None);
        write_empty_projection(&dir);
        assert_eq!(reader.registered_projects().expect("empty"), Some(vec![]));
        fs::remove_dir_all(dir).expect("cleanup");
    }

    #[test]
    fn registered_projects_rejects_non_file_and_corrupt_database() {
        let dir = temp_dir();
        let reader = ProjectionReader::for_data_dir(&dir);
        fs::create_dir(&reader.db_path).expect("create directory at projection path");
        assert!(matches!(reader.registered_projects(), Err(DbError::Io(_))));
        fs::remove_dir(&reader.db_path).expect("remove directory");
        fs::write(&reader.db_path, b"not a sqlite database").expect("write corrupt projection");
        assert!(matches!(
            reader.registered_projects(),
            Err(DbError::Sqlite(_))
        ));
        fs::remove_dir_all(dir).expect("cleanup");
    }

    #[test]
    fn registered_projects_rejects_invalid_order_and_incomplete_schema() {
        let dir = temp_dir();
        let reader = ProjectionReader::for_data_dir(&dir);
        write_empty_projection(&dir);
        let conn = Connection::open(&reader.db_path).expect("open projection");
        conn.execute(
            "UPDATE meta SET v = 'invalid' WHERE k = 'project_order_json'",
            [],
        )
        .expect("corrupt order");
        assert!(reader.registered_projects().is_err());
        conn.execute_batch(
            "UPDATE meta SET v = '[]' WHERE k = 'project_order_json';
             ALTER TABLE runs RENAME COLUMN run TO broken;",
        )
        .expect("break runs schema");
        assert!(matches!(
            reader.registered_projects(),
            Err(DbError::Sqlite(_))
        ));
        conn.execute_batch("ALTER TABLE runs RENAME COLUMN broken TO run; DROP TABLE cards;")
            .expect("remove cards table");
        assert!(matches!(reader.registered_projects(), Err(DbError::Io(_))));
        assert_eq!(
            reader
                .lookup_pr_commit_sha("local", None, None)
                .expect("PR lookup"),
            ProjectionPrShaLookup::ProjectionUnavailable
        );
        drop(conn);
        fs::remove_dir_all(dir).expect("cleanup");
    }

    #[test]
    fn state_root_mismatch_and_needs_you_lookup_reflect_projection_board() {
        let dir = temp_dir();
        let snapshot = serde_json::json!({
            "schema": "af-board/1",
            "state_root": "/custom/af/state",
            "projects": [{
                "id": "proj-1",
                "path": dir.display().to_string(),
                "board": {
                    "cards": [{
                        "key": "card-1",
                        "origin": "card:card-1",
                        "title": "Need approval",
                        "provider": "claude",
                        "host": "host-1",
                        "request_id": "req-1",
                        "run": "run-1",
                        "card_state": "NEEDS_YOU"
                    }],
                    "runs": [{
                        "run": "run-1",
                        "desired": "live",
                        "card_state": "NEEDS_YOU",
                        "actions": [{
                            "op": "approve",
                            "label": "Approve",
                            "argv": ["continue", "--run", "run-1", "--approve", "tok-1"]
                        }]
                    }]
                }
            }]
        });
        assert!(
            crate::projection_writer::ProjectionWriter::for_data_dir(&dir)
                .apply_snapshot_json(&snapshot.to_string())
                .expect("apply snapshot")
                .is_complete()
        );
        let reader = ProjectionReader::for_data_dir(&dir);
        let mismatch = reader.build_af_state_json(Some("/host/af/state"));
        assert_eq!(mismatch["state_root_mismatch"], true);
        assert_eq!(mismatch["projects"][0]["state_root_mismatch"], true);
        assert!(
            mismatch["state_root_warning"]
                .as_str()
                .unwrap_or("")
                .contains("differs from af state root")
        );
        assert!(
            reader
                .lookup_run_board_json("proj-1", "run-1", Some("/host/af/state"))
                .is_none()
        );
        let aligned = reader.build_af_state_json(Some("/custom/af/state/"));
        assert_eq!(aligned["state_root_mismatch"], false);
        assert_eq!(aligned["projects"][0]["state_root_mismatch"], false);
        assert!(aligned["state_root_warning"].is_null());

        let entries = reader.list_needs_you_board_entries();
        assert_eq!(entries.len(), 1);
        assert_eq!(entries[0].project, "proj-1");
        assert_eq!(entries[0].card_key, "card-1");
        assert_eq!(entries[0].run.as_deref(), Some("run-1"));
        let run_json = reader
            .lookup_run_board_json("proj-1", "run-1", Some("/custom/af/state/"))
            .expect("run json");
        assert_eq!(run_json["actions"][0]["op"], "approve");

        let conn = rusqlite::Connection::open(dir.join("projection.db")).expect("open proj db");
        conn.execute(
            "UPDATE cards SET card_state = 'WORKING' WHERE project = 'proj-1' AND run = 'run-1'",
            [],
        )
        .expect("revoke card");
        drop(conn);
        assert!(
            reader
                .lookup_run_board_json("proj-1", "run-1", Some("/custom/af/state/"))
                .is_none()
        );
        fs::remove_dir_all(dir).expect("cleanup");
    }
}
