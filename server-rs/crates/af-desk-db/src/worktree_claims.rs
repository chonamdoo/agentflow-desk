use std::collections::HashSet;
use std::fs::{self, Metadata};
use std::io::{self, ErrorKind};
use std::os::unix::fs::MetadataExt;
use std::path::Path;
use std::sync::atomic::{AtomicU64, Ordering};
use std::sync::{LazyLock, Mutex, MutexGuard, PoisonError};
use std::time::UNIX_EPOCH;

use rusqlite::{Connection, OptionalExtension, params};
use serde_json::{Value, json};

use crate::migrate::{DbError, DeskDb};
use crate::models::SessionRecord;
use crate::read::get_session_on_conn;
use crate::write::{now_iso, with_write_tx};
use crate::write_sessions::{
    has_open_pull_request, mark_session_worktree_removed_on_conn, normalize_worktree_path_key,
    project_path_covers_cwd, resolve_existing_prefix_canonical, worktree_path_covers_cwd,
    worktree_paths_match,
};

const IDENTITY_KEY_PREFIX: &str = "session_worktree_identity:";
const FINGERPRINT_PREFIX: &str = "v2|";
const OPEN_TURN_SQL: &str = "EXISTS(SELECT 1 FROM turns WHERE turns.session_id = sessions.id \
     AND turns.status IN ('running', 'starting', 'queued'))";

static NEXT_TOKEN: AtomicU64 = AtomicU64::new(1);
static CLAIMED: LazyLock<Mutex<Vec<ClaimedPath>>> = LazyLock::new(Mutex::default);

struct ClaimedPath {
    token: u64,
    stored: String,
    canonical: String,
}

impl ClaimedPath {
    fn covers(&self, candidate: &str) -> bool {
        covers_path(&self.stored, candidate) || covers_path(&self.canonical, candidate)
    }
}

pub struct WorktreeRetirementClaim {
    token: u64,
    pub recorded_identity: Option<String>,
    pub peer_ids: Vec<String>,
}

impl Drop for WorktreeRetirementClaim {
    fn drop(&mut self) {
        claimed_paths().retain(|claimed| claimed.token != self.token);
    }
}

fn claimed_paths() -> MutexGuard<'static, Vec<ClaimedPath>> {
    CLAIMED.lock().unwrap_or_else(PoisonError::into_inner)
}

fn covers_path(base: &str, candidate: &str) -> bool {
    Path::new(candidate.trim()).is_absolute() && project_path_covers_cwd(base, candidate)
}

fn paths_in_use(worktree: Option<String>, removed: bool, cwd: String) -> Vec<String> {
    let worktree = worktree.filter(|path| !path.trim().is_empty());
    match worktree {
        Some(path) if removed && worktree_path_covers_cwd(&path, &cwd) => Vec::new(),
        Some(path) if !removed => vec![path, cwd],
        _ => vec![cwd],
    }
}

fn is_absence(err: &io::Error) -> bool {
    matches!(err.kind(), ErrorKind::NotFound | ErrorKind::NotADirectory)
}

fn directory_key(meta: &Metadata) -> Option<String> {
    let created = meta.created().ok()?.duration_since(UNIX_EPOCH).ok()?;
    Some(format!("{}:{}", meta.ino(), created.as_nanos()))
}

fn registration_identity(worktree: &Path) -> Option<String> {
    let git_entry = worktree.join(".git");
    if !fs::symlink_metadata(&git_entry).ok()?.is_file() {
        return None;
    }
    let link = fs::read_to_string(&git_entry).ok()?;
    let unregistered = || Some(format!("unregistered:{}", link.trim()));
    let Some(target) = link.trim().strip_prefix("gitdir:") else {
        return unregistered();
    };
    let admin = match fs::canonicalize(worktree.join(target.trim())) {
        Ok(admin) => admin,
        Err(err) if is_absence(&err) => return unregistered(),
        Err(_) => return None,
    };
    let registered = match fs::read_to_string(admin.join("gitdir")) {
        Ok(registered) => registered,
        Err(err) if is_absence(&err) => return unregistered(),
        Err(_) => return None,
    };
    let actual = fs::canonicalize(&git_entry).ok()?;
    match fs::canonicalize(admin.join(registered.trim())) {
        Ok(path) if path == actual => {}
        Ok(_) => return unregistered(),
        Err(err) if is_absence(&err) => return unregistered(),
        Err(_) => return None,
    }
    let meta = fs::metadata(&admin).ok()?;
    Some(format!(
        "{}:{}:{}",
        meta.dev(),
        directory_key(&meta)?,
        admin.display()
    ))
}

pub fn worktree_fingerprint(path: &Path, meta: &Metadata) -> Option<String> {
    let directory = directory_key(meta)?;
    let registration = registration_identity(path)?;
    let current = fs::symlink_metadata(path).ok()?;
    (current.dev() == meta.dev()
        && current.ino() == meta.ino()
        && directory_key(&current).as_deref() == Some(directory.as_str()))
    .then(|| {
        format!(
            "{FINGERPRINT_PREFIX}{directory}|{}|{registration}",
            meta.dev()
        )
    })
}

fn holds_other_directory(path: &str, recorded: &str) -> bool {
    let Some(expected_dir) = recorded
        .strip_prefix(FINGERPRINT_PREFIX)
        .and_then(|rest| rest.split('|').next())
    else {
        return false;
    };
    fs::symlink_metadata(path).is_ok_and(|meta| {
        !meta.is_dir() || directory_key(&meta).is_some_and(|current| current != expected_dir)
    })
}

fn is_same_stored_path(stored: Option<&str>, target: &str) -> bool {
    stored.and_then(normalize_worktree_path_key).as_deref() == Some(target)
}

fn is_absent(path: &str) -> bool {
    fs::symlink_metadata(path).is_err_and(|err| is_absence(&err))
}

fn is_claimed_by_other(path: &str, holder_token: Option<u64>) -> bool {
    claimed_paths()
        .iter()
        .any(|claim| Some(claim.token) != holder_token && claim.covers(path))
}

fn may_record_removal(path: &str, recorded: Option<&str>, holder_token: Option<u64>) -> bool {
    !is_claimed_by_other(path, holder_token)
        && (is_absent(path) || recorded.is_some_and(|id| holds_other_directory(path, id)))
}

pub fn ensure_paths_not_retiring(paths: &[&str]) -> Result<(), DbError> {
    let claimed = claimed_paths();
    if claimed
        .iter()
        .any(|claim| paths.iter().any(|path| claim.covers(path)))
    {
        return Err(DbError::Conflict {
            code: "worktree_retiring",
            message: "The worktree is being cleaned up; try again shortly".to_string(),
        });
    }
    Ok(())
}

pub(crate) fn ensure_session_worktree_available_on_conn(
    conn: &Connection,
    session_id: &str,
) -> Result<(), DbError> {
    if claimed_paths().is_empty() {
        return Ok(());
    }
    let Some(paths) = conn
        .query_row(
            "SELECT worktree_path, worktree_removed_at IS NOT NULL, cwd FROM sessions WHERE id = ?1",
            [session_id],
            |row| Ok(paths_in_use(row.get(0)?, row.get(1)?, row.get(2)?)),
        )
        .optional()?
    else {
        return Ok(());
    };
    let paths: Vec<&str> = paths.iter().map(String::as_str).collect();
    ensure_paths_not_retiring(&paths)
}

pub(crate) fn record_worktree_identity_on_conn(
    conn: &Connection,
    session_id: &str,
    path: &str,
    forked_from: Option<&str>,
    now: &str,
) -> Result<(), DbError> {
    let Some(key) = normalize_worktree_path_key(path) else {
        return Ok(());
    };
    let Some(identity) = fs::symlink_metadata(&key)
        .ok()
        .filter(Metadata::is_dir)
        .and_then(|meta| worktree_fingerprint(Path::new(&key), &meta))
    else {
        return Ok(());
    };
    if let Some(forked_from) = forked_from
        && !fork_may_record_identity_on_conn(conn, forked_from, &key, &identity)?
    {
        return Ok(());
    }
    conn.execute(
        "INSERT INTO desk_flags (key, value, updated_at) VALUES (?1, ?2, ?3) \
         ON CONFLICT(key) DO UPDATE SET value = excluded.value, updated_at = excluded.updated_at",
        params![
            format!("{IDENTITY_KEY_PREFIX}{session_id}"),
            json!({ "path": key, "id": identity }).to_string(),
            now
        ],
    )?;
    Ok(())
}

fn fork_may_record_identity_on_conn(
    conn: &Connection,
    forked_from: &str,
    workspace: &str,
    identity: &str,
) -> Result<bool, DbError> {
    let origin = serde_json::from_str::<Value>(forked_from)?;
    let Some(source_id) = origin["sessionId"].as_str() else {
        return Ok(false);
    };
    let source: Option<(Option<String>, String)> = conn
        .query_row(
            "SELECT worktree_path, cwd FROM sessions WHERE id = ?1",
            [source_id],
            |row| Ok((row.get(0)?, row.get(1)?)),
        )
        .optional()?;
    let Some((worktree, cwd)) = source else {
        return Ok(false);
    };
    let shares_workspace = worktree
        .iter()
        .chain([&cwd])
        .any(|path| worktree_paths_match(path, workspace));
    Ok(!shares_workspace
        || recorded_identity_on_conn(conn, source_id, workspace)?.as_deref() == Some(identity))
}

fn recorded_identity_on_conn(
    conn: &Connection,
    session_id: &str,
    worktree_path: &str,
) -> Result<Option<String>, DbError> {
    let raw: Option<String> = conn
        .query_row(
            "SELECT value FROM desk_flags WHERE key = ?1",
            [format!("{IDENTITY_KEY_PREFIX}{session_id}")],
            |row| row.get(0),
        )
        .optional()?;
    Ok(raw
        .and_then(|raw| serde_json::from_str::<Value>(&raw).ok())
        .filter(|value| {
            value["path"].as_str() == normalize_worktree_path_key(worktree_path).as_deref()
        })
        .and_then(|value| value["id"].as_str().map(ToString::to_string))
        .filter(|id| id.starts_with(FINGERPRINT_PREFIX)))
}

pub(crate) fn worktree_was_replaced_on_conn(
    conn: &Connection,
    session: &SessionRecord,
) -> Result<bool, DbError> {
    let Some(path) = session
        .worktree_path
        .as_deref()
        .map(str::trim)
        .filter(|path| !path.is_empty() && session.worktree_removed_at.is_none())
    else {
        return Ok(false);
    };
    let Some(recorded) = recorded_identity_on_conn(conn, &session.id, path)? else {
        return Ok(false);
    };
    Ok(holds_other_directory(path, &recorded))
}

fn worktree_is_in_use_on_conn(
    conn: &Connection,
    session_id: &str,
    target: &ClaimedPath,
) -> Result<bool, DbError> {
    let mut stmt = conn.prepare(&format!(
        "SELECT worktree_path, worktree_removed_at IS NOT NULL, cwd FROM sessions \
         WHERE id != ?1 AND (archived_at IS NULL OR {OPEN_TURN_SQL})"
    ))?;
    let mut rows = stmt.query([session_id])?;
    let mut checked = HashSet::new();
    while let Some(row) = rows.next()? {
        for path in paths_in_use(row.get(0)?, row.get(1)?, row.get(2)?) {
            if !checked.contains(&path) {
                if target.covers(&path) {
                    return Ok(true);
                }
                checked.insert(path);
            }
        }
    }
    Ok(false)
}

impl DeskDb {
    pub fn ensure_session_worktree_available(&self, session_id: &str) -> Result<(), DbError> {
        self.with_conn(|conn| ensure_session_worktree_available_on_conn(conn, session_id))
    }

    pub fn claim_worktree_retirement(
        &self,
        session_id: &str,
        worktree_path: &str,
        stale_cutoff: Option<&str>,
    ) -> Result<Option<WorktreeRetirementClaim>, DbError> {
        let Some(stored) = normalize_worktree_path_key(worktree_path) else {
            return Ok(None);
        };
        let canonical = resolve_existing_prefix_canonical(Path::new(&stored))
            .map_or_else(|| stored.clone(), |path| path.display().to_string());
        let target = ClaimedPath {
            token: NEXT_TOKEN.fetch_add(1, Ordering::Relaxed),
            stored,
            canonical,
        };
        let claim = self.with_write_tx(|tx| {
            let (current, removed, updated_at, pr, busy, archived): (
                Option<String>,
                bool,
                String,
                Option<String>,
                bool,
                bool,
            ) = tx.query_row(
                &format!(
                    "SELECT worktree_path, worktree_removed_at IS NOT NULL, updated_at, pr, \
                     (archived_at IS NULL AND LOWER(status) IN ('running', 'queued', 'starting')) \
                     OR {OPEN_TURN_SQL}, archived_at IS NOT NULL FROM sessions WHERE id = ?1"
                ),
                [session_id],
                |row| {
                    Ok((
                        row.get(0)?,
                        row.get(1)?,
                        row.get(2)?,
                        row.get(3)?,
                        row.get(4)?,
                        row.get(5)?,
                    ))
                },
            )?;
            let restored = stale_cutoff.is_none() && !archived;
            let moved_on = !is_same_stored_path(current.as_deref(), &target.stored);
            let no_longer_stale = stale_cutoff.is_some_and(|cutoff| {
                updated_at.as_str() > cutoff || has_open_pull_request(pr.as_deref())
            });
            if removed
                || busy
                || restored
                || moved_on
                || no_longer_stale
                || worktree_is_in_use_on_conn(tx, session_id, &target)?
            {
                return Ok(None);
            }
            let recorded_identity = recorded_identity_on_conn(tx, session_id, &target.stored)?;
            let mut claimed = claimed_paths();
            if claimed.iter().any(|other| {
                other.covers(&target.canonical)
                    || other.covers(&target.stored)
                    || target.covers(&other.canonical)
                    || target.covers(&other.stored)
            }) {
                return Ok(None);
            }
            let token = target.token;
            claimed.push(target);
            Ok(Some(WorktreeRetirementClaim {
                token,
                recorded_identity,
                peer_ids: Vec::new(),
            }))
        })?;
        let Some(mut claim) = claim else {
            return Ok(None);
        };
        claim.peer_ids = self.find_sessions_referencing_worktree(session_id, worktree_path)?;
        Ok(Some(claim))
    }

    pub fn record_absent_worktree(
        &self,
        session_id: &str,
        worktree_path: &str,
    ) -> Result<Option<SessionRecord>, DbError> {
        let Some(target) = normalize_worktree_path_key(worktree_path) else {
            return Ok(None);
        };
        let now = now_iso();
        self.with_conn(|conn| {
            with_write_tx(conn, |tx| {
                if ensure_paths_not_retiring(&[&target]).is_err() || !is_absent(&target) {
                    return Ok(None);
                }
                let mut stmt = tx.prepare(&format!(
                    "SELECT id, worktree_path FROM sessions \
                     WHERE worktree_removed_at IS NULL AND worktree_path IS NOT NULL \
                       AND (id = ?1 OR archived_at IS NOT NULL) AND NOT {OPEN_TURN_SQL}"
                ))?;
                let rows = stmt
                    .query_map([session_id], |row| {
                        Ok((row.get::<_, String>(0)?, row.get::<_, String>(1)?))
                    })?
                    .collect::<Result<Vec<_>, _>>()?;
                let mut session = None;
                for (id, path) in rows {
                    if !is_same_stored_path(Some(&path), &target) {
                        continue;
                    }
                    let updated = mark_session_worktree_removed_on_conn(tx, &id, &now)?;
                    if id == session_id {
                        session = Some(updated);
                    }
                }
                Ok(session)
            })
        })
    }

    pub fn record_replaced_worktree(
        &self,
        session_id: &str,
        worktree_path: &str,
        claim: Option<&WorktreeRetirementClaim>,
    ) -> Result<SessionRecord, DbError> {
        let now = now_iso();
        let holder_token = claim.map(|c| c.token);
        self.with_write_tx(|tx| {
            let current = get_session_on_conn(tx, session_id)?;
            let recorded = recorded_identity_on_conn(tx, session_id, worktree_path)?;
            let displaced = normalize_worktree_path_key(worktree_path).is_some_and(|path| {
                is_same_stored_path(current.worktree_path.as_deref(), &path)
                    && may_record_removal(&path, recorded.as_deref(), holder_token)
            });
            if !displaced {
                return Ok(current);
            }
            if let Some(identity) = recorded {
                let mut stmt = tx.prepare(
                    "SELECT sessions.id, json_extract(desk_flags.value, '$.path'), \
                     sessions.worktree_path FROM sessions \
                     JOIN desk_flags ON desk_flags.key = ?1 || sessions.id \
                     WHERE sessions.id != ?2 AND sessions.archived_at IS NOT NULL \
                       AND sessions.worktree_removed_at IS NULL \
                       AND json_extract(desk_flags.value, '$.id') = ?3",
                )?;
                let peers = stmt
                    .query_map(params![IDENTITY_KEY_PREFIX, session_id, identity], |row| {
                        Ok((
                            row.get::<_, String>(0)?,
                            row.get::<_, String>(1)?,
                            row.get::<_, Option<String>>(2)?,
                        ))
                    })?
                    .collect::<Result<Vec<_>, _>>()?;
                for (peer, path, stored) in peers {
                    if is_same_stored_path(stored.as_deref(), &path)
                        && may_record_removal(&path, Some(&identity), holder_token)
                    {
                        mark_session_worktree_removed_on_conn(tx, &peer, &now)?;
                    }
                }
            }
            mark_session_worktree_removed_on_conn(tx, session_id, &now)
        })
    }
}

#[cfg(test)]
mod tests {
    use std::path::PathBuf;

    use super::*;
    use crate::write_sessions::TurnOrigin;
    use crate::write_usage::UsageInitiatorKind;

    struct Fixture {
        root: PathBuf,
        worktree: PathBuf,
        db: DeskDb,
    }

    impl Fixture {
        fn new() -> Self {
            let root = std::env::temp_dir().join(format!("af-claim-{}", uuid::Uuid::new_v4()));
            let worktree = root.join("wt");
            let migrations = crate::test_support::migrations_dir();
            let fixture = Self {
                root,
                worktree,
                db: DeskDb::open_in_memory(Some(&migrations)).expect("db"),
            };
            fixture.add_worktree();
            fixture
        }

        fn add_worktree(&self) {
            fs::create_dir_all(self.worktree.join("sub")).expect("worktree");
            fs::write(self.worktree.join(".git"), "gitdir: /elsewhere\n").expect("gitfile");
        }

        fn replace_worktree(&self) {
            fs::rename(&self.worktree, self.root.join("moved")).expect("move original");
            self.add_worktree();
        }

        fn register_worktree(&self) {
            let admin = self.root.join("admin");
            if admin.exists() {
                fs::rename(&admin, self.root.join("old-admin")).expect("set old admin aside");
            }
            fs::create_dir(&admin).expect("admin folder");
            let git_entry = self.worktree.join(".git");
            fs::write(&git_entry, format!("gitdir: {}\n", admin.display())).expect("gitfile");
            fs::write(admin.join("gitdir"), git_entry.display().to_string()).expect("gitdir");
        }

        fn fingerprint(&self) -> Option<String> {
            let meta = fs::metadata(&self.worktree).expect("worktree metadata");
            worktree_fingerprint(&self.worktree, &meta)
        }

        fn recorded(&self, id: &str) -> Option<String> {
            self.db
                .with_conn(|conn| recorded_identity_on_conn(conn, id, &self.path()))
                .expect("recorded identity")
        }

        fn set_identity(&self, id: &str, identity: &str) {
            let value = json!({ "path": self.path(), "id": identity }).to_string();
            self.db
                .with_conn(|conn| {
                    conn.execute(
                        "UPDATE desk_flags SET value = ?2 WHERE key = ?1",
                        [format!("{IDENTITY_KEY_PREFIX}{id}"), value],
                    )?;
                    Ok(())
                })
                .expect("set identity");
        }

        fn fork(&self, id: &str) -> SessionRecord {
            self.db
                .fork_session(id, &json!({}), UsageInitiatorKind::Unknown)
                .expect("fork")
                .0
        }

        fn archive(&self, id: &str) {
            self.db.set_session_archived(id, true).expect("archive");
        }

        fn path(&self) -> String {
            self.worktree.display().to_string()
        }

        fn try_session(&self, cwd: &str, worktree: Option<&str>) -> Result<String, DbError> {
            self.db
                .create_session(
                    &json!({ "provider": "claude", "cwd": cwd, "worktreePath": worktree }),
                    UsageInitiatorKind::Unknown,
                )
                .map(|(session, _)| session.id)
        }

        fn session(&self) -> String {
            self.try_session(&self.path(), Some(&self.path()))
                .expect("session")
        }

        fn claim(&self, id: &str) -> Option<WorktreeRetirementClaim> {
            self.db
                .claim_worktree_retirement(id, &self.path(), None)
                .expect("claim")
        }

        fn claim_inactive(&self, id: &str) -> Option<WorktreeRetirementClaim> {
            self.db
                .claim_worktree_retirement(id, &self.path(), Some("9999-12-31T00:00:00Z"))
                .expect("inactive claim")
        }

        fn set_worktree_path(&self, id: &str, path: &str) {
            self.db
                .with_conn(|conn| {
                    conn.execute(
                        "UPDATE sessions SET worktree_path = ?2 WHERE id = ?1",
                        [id, path],
                    )?;
                    Ok(())
                })
                .expect("set worktree path");
        }

        fn is_detached(&self, id: &str) -> bool {
            let session = self.db.get_session(id).expect("session");
            session.worktree_removed_at.is_some()
        }
    }

    impl Drop for Fixture {
        fn drop(&mut self) {
            let _ = fs::remove_dir_all(&self.root);
        }
    }

    fn is_retiring<T>(result: Result<T, DbError>) -> bool {
        matches!(
            result,
            Err(DbError::Conflict {
                code: "worktree_retiring",
                ..
            })
        )
    }

    #[test]
    fn worktree_claim_blocks_every_acquisition_until_it_is_released() {
        let fixture = Fixture::new();
        let owner = fixture.session();
        let peer = fixture.session();
        fixture
            .db
            .set_session_archived(&peer, true)
            .expect("archive peer");
        let claim = fixture.claim_inactive(&owner).expect("only live owner");
        assert_eq!(claim.peer_ids, std::slice::from_ref(&peer));
        assert!(fixture.claim_inactive(&owner).is_none());

        let sub = fixture.worktree.join("sub").display().to_string();
        let turn = || {
            fixture.db.append_session_turn_message(
                &owner,
                "messages",
                &json!({ "input": { "text": "go" } }),
                TurnOrigin::Owner,
            )
        };
        assert!(is_retiring(fixture.try_session(&sub, None)));
        assert!(is_retiring(fixture.db.set_session_archived(&peer, false)));
        assert!(is_retiring(fixture.db.fork_session(
            &owner,
            &json!({}),
            UsageInitiatorKind::Unknown
        )));
        assert!(is_retiring(turn()));
        assert!(is_retiring(fixture.db.resume_session_recovery(&owner)));

        drop(claim);
        turn().expect("turn after release");
        assert!(fixture.claim_inactive(&owner).is_none());
    }

    #[test]
    fn worktree_claim_refuses_a_session_restored_just_before_the_claim() {
        let fixture = Fixture::new();
        let owner = fixture.session();
        fixture.archive(&owner);
        fixture
            .db
            .set_session_archived(&owner, false)
            .expect("restore");

        assert!(fixture.claim(&owner).is_none());
        assert!(ensure_paths_not_retiring(&[&fixture.path()]).is_ok());
        assert!(!fixture.is_detached(&owner));

        fixture.archive(&owner);
        assert!(fixture.claim(&owner).is_some());
    }

    #[test]
    fn worktree_removal_is_not_recorded_for_sessions_that_moved_to_another_path() {
        let fixture = Fixture::new();
        let owner = fixture.session();
        let peer = fixture.session();
        fixture.archive(&owner);
        fixture.archive(&peer);
        let elsewhere = fixture.root.join("elsewhere").display().to_string();
        let replaced = || {
            fixture
                .db
                .record_replaced_worktree(&owner, &fixture.path(), None)
                .expect("record replacement")
        };
        fixture.set_worktree_path(&owner, &elsewhere);
        fixture.set_worktree_path(&peer, &elsewhere);
        fs::rename(&fixture.worktree, fixture.root.join("moved")).expect("move original");
        let absent = fixture
            .db
            .record_absent_worktree(&owner, &fixture.path())
            .expect("record absence");
        assert!(absent.is_none());
        fixture.add_worktree();
        assert!(replaced().worktree_removed_at.is_none());

        fixture.set_worktree_path(&owner, &fixture.path());
        assert!(replaced().worktree_removed_at.is_some());
        assert!(!fixture.is_detached(&peer));
    }

    #[test]
    fn worktree_identity_does_not_follow_a_symlink_at_the_worktree_path() {
        let fixture = Fixture::new();
        let owner = fixture.session();
        fixture.archive(&owner);
        let moved = fixture.root.join("moved");
        fs::rename(&fixture.worktree, &moved).expect("move original");
        std::os::unix::fs::symlink(&moved, &fixture.worktree).expect("link to original");

        let aliased = fixture.session();
        assert!(fixture.recorded(&aliased).is_none());
        let absent = fixture
            .db
            .record_absent_worktree(&owner, &fixture.path())
            .expect("record absence");
        assert!(absent.is_none());
        let replaced = fixture
            .db
            .record_replaced_worktree(&owner, &fixture.path(), None)
            .expect("record replacement");
        assert!(replaced.worktree_removed_at.is_some());
        assert!(!fixture.is_detached(&aliased));
    }

    #[test]
    fn worktree_claim_refuses_a_live_session_below_the_worktree_and_fresh_activity() {
        let fixture = Fixture::new();
        let owner = fixture.session();
        assert!(
            fixture
                .db
                .claim_worktree_retirement(&owner, &fixture.path(), Some("2000-01-01T00:00:00Z"))
                .expect("stale check")
                .is_none()
        );
        fixture.archive(&owner);
        let sub = fixture.worktree.join("sub").display().to_string();
        let below = fixture.try_session(&sub, None).expect("nested session");
        assert!(fixture.claim(&owner).is_none());
        fixture
            .db
            .set_session_archived(&below, true)
            .expect("archive nested");
        assert!(fixture.claim(&owner).is_some());
    }

    #[test]
    fn worktree_identity_detaches_archived_sessions_from_a_reused_path() {
        let fixture = Fixture::new();
        let old = fixture.session();
        let peer = fixture.session();
        let forked_from = fixture.session();
        for id in [&old, &peer, &forked_from] {
            fixture.db.set_session_archived(id, true).expect("archive");
        }
        fixture.replace_worktree();
        let newcomer = fixture.session();
        fixture
            .db
            .set_session_archived(&newcomer, true)
            .expect("archive newcomer");

        let (fork, _) = fixture
            .db
            .fork_session(&forked_from, &json!({}), UsageInitiatorKind::Unknown)
            .expect("fork");
        assert_ne!(fork.worktree_path.as_deref(), Some(fixture.path().as_str()));
        assert_ne!(fork.cwd, fixture.path());

        let (restored, _) = fixture
            .db
            .set_session_archived(&old, false)
            .expect("unarchive");
        assert!(restored.worktree_removed_at.is_some());
        fixture
            .db
            .record_replaced_worktree(&old, &fixture.path(), None)
            .expect("record replacement");
        assert!(fixture.is_detached(&peer));
        assert!(!fixture.is_detached(&newcomer));
    }

    #[test]
    fn worktree_fork_never_gains_ownership_from_an_unknown_identity() {
        let fixture = Fixture::new();
        fixture.register_worktree();
        let source = fixture.session();
        let owned = fixture.fork(&source);
        assert!(fixture.recorded(&source).is_some());
        assert_eq!(fixture.recorded(&owned.id), fixture.recorded(&source));

        fixture.set_identity(&source, "1:1");
        let legacy_fork = fixture.fork(&source);
        let nested_fork = fixture.fork(&legacy_fork.id);
        for fork in [&legacy_fork, &nested_fork] {
            assert_eq!(fork.worktree_path.as_deref(), Some(fixture.path().as_str()));
            assert!(fixture.recorded(&fork.id).is_none());
        }
        for id in [&source, &owned.id, &legacy_fork.id, &nested_fork.id] {
            fixture.archive(id);
        }
        let claim = fixture.claim(&legacy_fork.id).expect("claim");
        assert!(claim.recorded_identity.is_none());
    }

    #[test]
    fn worktree_derived_from_a_legacy_session_owns_its_own_new_folder() {
        let fixture = Fixture::new();
        let legacy_path = fixture.root.join("legacy").display().to_string();
        let source = fixture
            .try_session(&legacy_path, Some(&legacy_path))
            .expect("legacy session");
        let (derived, _) = fixture
            .db
            .create_derived_session(
                &json!({
                    "provider": "claude",
                    "cwd": fixture.path(),
                    "worktreePath": fixture.path(),
                    "forkedFrom": { "sessionId": source, "kind": "fork" }
                }),
                None,
                None,
                UsageInitiatorKind::Unknown,
            )
            .expect("derived session");
        assert!(fixture.recorded(&derived.id).is_some());
        assert_eq!(fixture.recorded(&derived.id), fixture.fingerprint());
    }

    #[test]
    fn worktree_identity_changes_with_its_registration_in_the_same_folder() {
        let fixture = Fixture::new();
        fixture.register_worktree();
        let session = fixture.session();
        let recorded = fixture.recorded(&session);
        assert!(recorded.is_some());
        assert_eq!(recorded, fixture.fingerprint());

        fixture.register_worktree();
        fixture.archive(&session);
        let claim = fixture.claim(&session).expect("claim");
        assert_eq!(claim.recorded_identity, recorded);
        assert!(fixture.fingerprint().is_some());
        assert_ne!(fixture.fingerprint(), recorded);
        let kept = fixture
            .db
            .record_replaced_worktree(&session, &fixture.path(), Some(&claim))
            .expect("same folder");
        assert!(kept.worktree_removed_at.is_none());
        drop(claim);

        let fork = fixture.fork(&session);
        assert_eq!(fork.worktree_path.as_deref(), Some(fixture.path().as_str()));
        assert!(fixture.recorded(&fork.id).is_none());
    }

    #[test]
    fn worktree_moved_by_another_claim_is_not_recorded_as_removed() {
        let fixture = Fixture::new();
        let owner = fixture.session();
        let peer = fixture.session();
        fixture.archive(&owner);
        fixture.archive(&peer);
        let moved = fixture.root.join("moved");
        let replaced = |id: &str, claim: Option<&WorktreeRetirementClaim>| {
            fixture
                .db
                .record_replaced_worktree(id, &fixture.path(), claim)
                .expect("record replacement")
        };

        let claim = fixture.claim(&owner).expect("claim");
        fs::rename(&fixture.worktree, &moved).expect("move aside");
        let sub = fixture.worktree.join("sub").display().to_string();
        assert!(is_retiring(ensure_paths_not_retiring(&[&sub])));
        assert!(is_retiring(
            fixture.db.ensure_session_worktree_available(&owner)
        ));
        for id in [&owner, &peer] {
            let absent = fixture
                .db
                .record_absent_worktree(id, &fixture.path())
                .expect("record absence");
            assert!(absent.is_none());
            assert!(replaced(id, None).worktree_removed_at.is_none());
        }
        fixture.add_worktree();
        assert!(replaced(&owner, None).worktree_removed_at.is_none());
        assert!(replaced(&peer, None).worktree_removed_at.is_none());
        fs::remove_dir_all(&fixture.worktree).expect("remove newcomer");

        fs::rename(&moved, &fixture.worktree).expect("move back");
        drop(claim);
        assert!(ensure_paths_not_retiring(&[&sub]).is_ok());
        assert!(fixture.db.ensure_session_worktree_available(&owner).is_ok());
        assert!(replaced(&peer, None).worktree_removed_at.is_none());
        assert!(!fixture.is_detached(&owner));

        let second_claim = fixture.claim(&owner).expect("second claim");
        fs::rename(&fixture.worktree, &moved).expect("lose worktree");
        assert!(replaced(&owner, None).worktree_removed_at.is_none());
        assert!(!fixture.is_detached(&peer));
        assert!(
            replaced(&owner, Some(&second_claim))
                .worktree_removed_at
                .is_some()
        );
        assert!(fixture.is_detached(&peer));
    }

    #[test]
    fn worktree_identity_preserves_link_on_device_only_shift_and_still_blocks_deletion() {
        let fixture = Fixture::new();
        fixture.register_worktree();
        let owner = fixture.session();
        let meta = fs::symlink_metadata(&fixture.worktree).expect("metadata");
        let dir_key = directory_key(&meta).expect("directory key");
        let other_dev = meta.dev().wrapping_add(1);
        let current_fp = fixture.fingerprint().expect("current fingerprint");
        let other_device_id = format!("{FINGERPRINT_PREFIX}{dir_key}|{other_dev}|unregistered:x");

        assert_ne!(current_fp, other_device_id);
        assert!(!holds_other_directory(&fixture.path(), &other_device_id));

        fixture.set_identity(&owner, &other_device_id);
        fixture.archive(&owner);
        let claim = fixture.claim(&owner).expect("claim");
        assert_eq!(
            claim.recorded_identity.as_deref(),
            Some(other_device_id.as_str())
        );
        assert_ne!(
            claim.recorded_identity.as_deref(),
            Some(current_fp.as_str())
        );
        assert!(
            fixture
                .db
                .ensure_session_worktree_available("missing-session")
                .is_ok()
        );
        let kept = fixture
            .db
            .record_replaced_worktree(&owner, &fixture.path(), Some(&claim))
            .expect("device-only shift must not detach");
        assert!(kept.worktree_removed_at.is_none());
        drop(claim);

        let (restored, _) = fixture
            .db
            .set_session_archived(&owner, false)
            .expect("unarchive");
        assert!(restored.worktree_removed_at.is_none());

        let other_dir_id = format!(
            "{FINGERPRINT_PREFIX}{}:0|{}|unregistered:x",
            meta.ino().wrapping_add(1),
            meta.dev()
        );
        assert!(holds_other_directory(&fixture.path(), &other_dir_id));
    }

    #[test]
    fn absent_worktree_is_recorded_before_its_path_can_be_reused() {
        let fixture = Fixture::new();
        let old = fixture.session();
        let live = fixture.session();
        fixture
            .db
            .set_session_archived(&old, true)
            .expect("archive");
        let record = || {
            fixture
                .db
                .record_absent_worktree(&old, &fixture.path())
                .expect("record absence")
        };
        assert!(record().is_none());
        fs::rename(&fixture.worktree, fixture.root.join("moved")).expect("move away");
        assert!(record().is_some());
        assert!(!fixture.is_detached(&live));

        fixture.add_worktree();
        let newcomer = fixture.session();
        assert!(record().is_none());
        assert!(fixture.is_detached(&old));
        assert!(!fixture.is_detached(&newcomer));
    }
}
