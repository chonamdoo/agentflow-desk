use std::collections::HashSet;
use std::fs::{self, Metadata};
use std::io::ErrorKind;
use std::os::unix::fs::MetadataExt;
use std::path::Path;
use std::sync::atomic::{AtomicU64, Ordering};
use std::sync::{LazyLock, Mutex, MutexGuard, PoisonError};
use std::time::UNIX_EPOCH;

use rusqlite::{Connection, OptionalExtension, params};
use serde_json::{Value, json};

use crate::migrate::{DbError, DeskDb};
use crate::models::SessionRecord;
use crate::write::{now_iso, with_write_tx};
use crate::write_sessions::{
    has_open_pull_request, mark_session_worktree_removed_on_conn, normalize_worktree_path_key,
    project_path_covers_cwd, resolve_existing_prefix_canonical, worktree_path_covers_cwd,
};

const IDENTITY_KEY_PREFIX: &str = "session_worktree_identity:";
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

pub fn worktree_fingerprint(meta: &Metadata) -> Option<String> {
    let created = meta.created().ok()?.duration_since(UNIX_EPOCH).ok()?;
    Some(format!("{}:{}", meta.ino(), created.as_nanos()))
}

pub(crate) fn ensure_paths_not_retiring(paths: &[&str]) -> Result<(), DbError> {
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
    let paths = conn.query_row(
        "SELECT worktree_path, worktree_removed_at IS NOT NULL, cwd FROM sessions WHERE id = ?1",
        [session_id],
        |row| Ok(paths_in_use(row.get(0)?, row.get(1)?, row.get(2)?)),
    )?;
    let paths: Vec<&str> = paths.iter().map(String::as_str).collect();
    ensure_paths_not_retiring(&paths)
}

pub(crate) fn record_worktree_identity_on_conn(
    conn: &Connection,
    session_id: &str,
    path: &str,
    now: &str,
) -> Result<(), DbError> {
    let Some(key) = normalize_worktree_path_key(path) else {
        return Ok(());
    };
    let git_entry = Path::new(&key).join(".git");
    let Some(identity) = fs::symlink_metadata(git_entry)
        .is_ok_and(|meta| meta.is_file())
        .then(|| fs::metadata(&key).ok())
        .flatten()
        .and_then(|meta| worktree_fingerprint(&meta))
    else {
        return Ok(());
    };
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
        .and_then(|value| value["id"].as_str().map(ToString::to_string)))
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
    Ok(fs::metadata(path)
        .ok()
        .and_then(|meta| worktree_fingerprint(&meta))
        .is_some_and(|current| current != recorded))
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
            let (current, removed, updated_at, pr, busy): (
                Option<String>,
                bool,
                String,
                Option<String>,
                bool,
            ) = tx.query_row(
                &format!(
                    "SELECT worktree_path, worktree_removed_at IS NOT NULL, updated_at, pr, \
                     (archived_at IS NULL AND LOWER(status) IN ('running', 'queued', 'starting')) \
                     OR {OPEN_TURN_SQL} FROM sessions WHERE id = ?1"
                ),
                [session_id],
                |row| {
                    Ok((
                        row.get(0)?,
                        row.get(1)?,
                        row.get(2)?,
                        row.get(3)?,
                        row.get(4)?,
                    ))
                },
            )?;
            let moved_on = current
                .as_deref()
                .and_then(normalize_worktree_path_key)
                .as_deref()
                != Some(target.stored.as_str());
            let no_longer_stale = stale_cutoff.is_some_and(|cutoff| {
                updated_at.as_str() > cutoff || has_open_pull_request(pr.as_deref())
            });
            if removed
                || busy
                || moved_on
                || no_longer_stale
                || worktree_is_in_use_on_conn(tx, session_id, &target)?
            {
                return Ok(None);
            }
            let recorded_identity = recorded_identity_on_conn(tx, session_id, &target.stored)?;
            let mut claimed = claimed_paths();
            if claimed
                .iter()
                .any(|other| other.covers(&target.canonical) || target.covers(&other.canonical))
            {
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
                let absent = fs::metadata(&target).is_err_and(|err| {
                    matches!(err.kind(), ErrorKind::NotFound | ErrorKind::NotADirectory)
                });
                if !absent {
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
                    if normalize_worktree_path_key(&path).as_deref() != Some(target.as_str()) {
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
    ) -> Result<SessionRecord, DbError> {
        let now = now_iso();
        self.with_write_tx(|tx| {
            if let Some(identity) = recorded_identity_on_conn(tx, session_id, worktree_path)? {
                let mut stmt = tx.prepare(
                    "SELECT sessions.id FROM sessions \
                     JOIN desk_flags ON desk_flags.key = ?1 || sessions.id \
                     WHERE sessions.id != ?2 AND sessions.archived_at IS NOT NULL \
                       AND sessions.worktree_removed_at IS NULL \
                       AND json_extract(desk_flags.value, '$.id') = ?3",
                )?;
                let peers = stmt
                    .query_map(params![IDENTITY_KEY_PREFIX, session_id, identity], |row| {
                        row.get::<_, String>(0)
                    })?
                    .collect::<Result<Vec<_>, _>>()?;
                for peer in peers {
                    mark_session_worktree_removed_on_conn(tx, &peer, &now)?;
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
        let claim = fixture.claim(&owner).expect("only live owner");
        assert_eq!(claim.peer_ids, [peer.clone()]);
        assert!(fixture.claim(&owner).is_none());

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
        assert!(fixture.claim(&owner).is_none());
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
            .record_replaced_worktree(&old, &fixture.path())
            .expect("record replacement");
        assert!(fixture.is_detached(&peer));
        assert!(!fixture.is_detached(&newcomer));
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
