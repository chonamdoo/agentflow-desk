use super::*;
use std::collections::BTreeSet;

pub struct BoardNotice {
    pub label: String,
    pub run_id: String,
    pub origin: Option<String>,
    pub request_id: Option<String>,
}

pub struct BoardWake {
    pub key: String,
    pub owner: Option<(String, String)>,
}

pub type BoardWakes = BTreeMap<(String, String), BoardWake>;

pub struct ReconciledBoard {
    pub eligible: BoardWakes,
    pub unowned: BTreeSet<(String, String)>,
    pub pending_changed: bool,
}

fn resolve_notices(
    conn: &Connection,
    project: &str,
    notices: &[BoardNotice],
    work_tasks: bool,
) -> Result<BoardWakes, DbError> {
    let mut query = conn.prepare_cached(
        "SELECT s.slice_id, s.parent_session_id,
            s.state != 'withdrawn' AND s.accepted_at IS NULL AND p.id IS NOT NULL
         FROM pm_swarm_slices s LEFT JOIN sessions p ON p.id = s.parent_session_id
            AND p.project_id = ?1 AND p.role = 'pm' AND p.deleted_at IS NULL
            AND p.archived_at IS NULL AND p.status != 'archived'
         WHERE s.project_id = ?1 AND s.parent_session_id IS NOT NULL
           AND s.completion_kind = 'checks'
           AND (s.af_run_id = ?2 OR s.slice_id IN (?2, ?3, ?4) OR s.request_id IN (?2, ?3, ?4))
         ORDER BY CASE WHEN s.af_run_id = ?2 THEN 0 WHEN s.slice_id = ?3 THEN 1
            WHEN s.request_id = ?4 THEN 2 ELSE 3 END, s.rowid DESC LIMIT 1",
    )?;
    let mut wakes = BoardWakes::new();
    for notice in notices {
        let origin = notice
            .origin
            .as_deref()
            .map(str::trim)
            .map(|s| s.strip_prefix("card:").unwrap_or(s))
            .filter(|s| !s.is_empty());
        let request = notice
            .request_id
            .as_deref()
            .map(str::trim)
            .filter(|s| !s.is_empty());
        let owner = if work_tasks {
            match query
                .query_row(params![project, notice.run_id, origin, request], |r| {
                    Ok((
                        r.get::<_, String>(0)?,
                        r.get::<_, String>(1)?,
                        r.get::<_, bool>(2)?,
                    ))
                })
                .optional()?
            {
                Some((slice, parent, true)) => Some((slice, parent)),
                Some(_) => continue,
                None => None,
            }
        } else {
            None
        };
        let slice = owner.as_ref().map_or("run", |(slice, _)| slice.as_str());
        let key = format!("board:{slice}:{}:{}", notice.label, notice.run_id);
        wakes.insert(
            (notice.label.clone(), notice.run_id.clone()),
            BoardWake { key, owner },
        );
    }
    Ok(wakes)
}

fn state(conn: &Connection, project: &str) -> Result<(i64, BTreeSet<String>), DbError> {
    let row = conn
        .query_row(
            "SELECT epoch, active_keys_json FROM pm_board_wake_state WHERE project_id=?1",
            [project],
            |r| Ok((r.get(0)?, r.get::<_, String>(1)?)),
        )
        .optional()?;
    match row {
        Some((epoch, raw)) => Ok((epoch, seen_keys(Some(&raw)).into_iter().collect())),
        None => Ok((0, BTreeSet::new())),
    }
}

fn prune_absent(
    tx: &Connection,
    project: &str,
    active: &BTreeSet<String>,
) -> Result<(bool, bool), DbError> {
    let mut removed = tx.execute(
        "DELETE FROM pm_board_wake_claims WHERE project_id=?1 AND wake_key NOT IN
            (SELECT value FROM json_each(?2))",
        params![project, serde_json::to_string(active)?],
    )? > 0;
    let mut seen = tx.prepare("SELECT slice_id,wake_seen FROM pm_swarm_slices WHERE project_id=?1 AND instr(wake_seen,'board:') > 0")?;
    let rows = seen
        .query_map([project], |r| {
            Ok((r.get::<_, String>(0)?, r.get::<_, String>(1)?))
        })?
        .collect::<Result<Vec<_>, _>>()?;
    for (slice, raw) in rows {
        let mut keys = seen_keys(Some(&raw));
        let before = keys.len();
        keys.retain(|k| !k.starts_with("board:") || active.contains(k));
        if before != keys.len() {
            tx.execute(
                "UPDATE pm_swarm_slices SET wake_seen=?2 WHERE slice_id=?1",
                params![slice, serde_json::to_string(&keys)?],
            )?;
            removed = true;
        }
    }
    let mut flags = tx.prepare(
        "SELECT s.id,f.value FROM sessions s JOIN desk_flags f ON f.key=?2 || s.id
         WHERE s.project_id=?1 AND s.role='pm' AND s.deleted_at IS NULL
         AND s.archived_at IS NULL AND s.status != 'archived'",
    )?;
    let rows = flags
        .query_map(params![project, PM_PENDING_WAKE_KEYS_PREFIX], |r| {
            Ok((r.get::<_, String>(0)?, r.get::<_, String>(1)?))
        })?
        .collect::<Result<Vec<_>, _>>()?;
    let mut changed = false;
    for (parent, raw) in rows {
        let mut keys = seen_keys(Some(&raw));
        let before = keys.len();
        keys.retain(|key| !key.starts_with("board:") || active.contains(key));
        if before != keys.len() {
            save_pending_on_tx(tx, &parent, &keys)?;
            changed = true;
        }
    }
    Ok((removed || changed, changed))
}

pub(crate) fn retire_board_wakes(tx: &Connection, project: &str) -> Result<(), DbError> {
    prune_absent(tx, project, &BTreeSet::new())?;
    tx.execute(
        "UPDATE pm_board_wake_state SET epoch=epoch+1,active_keys_json='[]' WHERE project_id=?1",
        [project],
    )?;
    Ok(())
}

fn undelivered(
    conn: &Connection,
    project: &str,
    mut wakes: BoardWakes,
    active: &BTreeSet<String>,
) -> Result<BoardWakes, DbError> {
    let mut suppressed = conn
        .prepare("SELECT wake_key FROM pm_board_wake_claims WHERE project_id=?1")?
        .query_map([project], |r| r.get::<_, String>(0))?
        .collect::<Result<HashSet<_>, _>>()?;
    let mut stmt = conn.prepare(
        "SELECT wake_seen FROM pm_swarm_slices WHERE project_id=?1 AND instr(wake_seen,'board:')>0
         UNION ALL SELECT f.value FROM sessions s JOIN desk_flags f ON f.key=?2 || s.id
            WHERE s.project_id=?1 AND s.role='pm' AND s.deleted_at IS NULL
            AND s.archived_at IS NULL AND s.status != 'archived'",
    )?;
    let mut rows = stmt.query(params![project, PM_PENDING_WAKE_KEYS_PREFIX])?;
    while let Some(row) = rows.next()? {
        suppressed.extend(seen_keys(Some(&row.get::<_, String>(0)?)));
    }
    wakes.retain(|_, w| active.contains(&w.key) && !suppressed.contains(&w.key));
    Ok(wakes)
}

fn settle(tx: &Connection, project: Option<&str>, session: Option<&str>) -> Result<bool, DbError> {
    let mut changed = false;
    let mut query = tx.prepare(
        "SELECT session_id,turn_id,slice_id,wake_key FROM pm_board_wake_claims
        WHERE (?1 IS NULL OR project_id=?1) AND (?2 IS NULL OR session_id=?2)",
    )?;
    let mut turns = BTreeMap::<(String, String), Vec<(String, String)>>::new();
    let mut rows = query.query(params![project, session])?;
    while let Some(row) = rows.next()? {
        turns
            .entry((row.get(0)?, row.get(1)?))
            .or_default()
            .push((row.get(2)?, row.get(3)?));
    }
    for ((parent, turn), marks) in turns {
        match pm_turn_hearing_on_conn(tx, &parent, &turn)? {
            PmTurnHearing::Pending => continue,
            PmTurnHearing::Heard => {
                for (slice, key) in marks {
                    changed |= mark_pm_wake_seen_on_tx(tx, &slice, &[&key], Some(&parent))?;
                }
            }
            PmTurnHearing::Missed => {}
        }
        tx.execute(
            "DELETE FROM pm_board_wake_claims WHERE session_id=?1 AND turn_id=?2",
            params![parent, turn],
        )?;
    }
    Ok(changed)
}

impl DeskDb {
    pub fn get_board_epoch(&self, project: &str) -> Result<i64, DbError> {
        self.with_conn(|conn| epoch_on_conn(conn, project))
    }

    pub fn reconcile_board_wakes(
        &self,
        project: &str,
        notices: &[BoardNotice],
        work_tasks: bool,
    ) -> Result<ReconciledBoard, DbError> {
        self.with_write_tx(|tx| {
            let registered: bool = tx.query_row(
                "SELECT EXISTS(SELECT 1 FROM projects WHERE id=?1 AND archived_at IS NULL)",
                [project],
                |r| r.get(0),
            )?;
            if !registered {
                return Ok(ReconciledBoard {
                    eligible: BoardWakes::new(),
                    unowned: BTreeSet::new(),
                    pending_changed: false,
                });
            }
            let wakes = resolve_notices(tx, project, notices, work_tasks)?;
            let active = wakes
                .values()
                .map(|w| w.key.clone())
                .collect::<BTreeSet<_>>();
            let (epoch, previous) = state(tx, project)?;
            let (removed, mut pending_changed) = prune_absent(tx, project, &active)?;
            if epoch == 0 || active != previous || removed {
                tx.execute(
                    "INSERT INTO pm_board_wake_state(project_id,epoch,active_keys_json)
                     VALUES(?1,1,?2) ON CONFLICT(project_id) DO UPDATE SET
                     epoch=epoch+1, active_keys_json=excluded.active_keys_json",
                    params![project, serde_json::to_string(&active)?],
                )?;
            }
            let baseline: bool = tx.query_row(
                "SELECT EXISTS(SELECT 1 FROM desk_flags WHERE key=?1)",
                [pm_board_wake_baseline_key(project)],
                |r| r.get(0),
            )?;
            if work_tasks && !baseline {
                for wake in wakes.values() {
                    if let Some((slice, parent)) = &wake.owner {
                        pending_changed |=
                            mark_pm_wake_seen_on_tx(tx, slice, &[&wake.key], Some(parent))?;
                    }
                }
                set_pm_board_wake_baseline_on_conn(tx, project)?;
            }
            pending_changed |= settle(tx, Some(project), None)?;
            let unowned = wakes
                .iter()
                .filter(|(_, wake)| wake.owner.is_none())
                .map(|(id, _)| id.clone())
                .collect();
            let eligible = undelivered(tx, project, wakes, &active)?;
            Ok(ReconciledBoard {
                eligible,
                unowned,
                pending_changed,
            })
        })
    }

    pub fn board_wakes_for_delivery(
        &self,
        project: &str,
        notices: &[BoardNotice],
        work_tasks: bool,
    ) -> Result<BoardWakes, DbError> {
        self.with_write_tx(|tx| {
            let wakes = resolve_notices(tx, project, notices, work_tasks)?;
            let (_, active) = state(tx, project)?;
            undelivered(tx, project, wakes, &active)
        })
    }

    pub fn claim_board_wake_keys(
        &self,
        project: &str,
        session: &str,
        turn: &str,
        read_epoch: Option<i64>,
        marks: &[PmWakeMark],
    ) -> Result<(), DbError> {
        self.with_write_tx(|tx| {
            if let Some(epoch) = read_epoch
                && epoch != epoch_on_conn(tx, project)?
            {
                return Ok(());
            }
            if is_archived_on_conn(tx, session)? {
                return Ok(());
            }
            let mut insert = tx.prepare_cached(
                "INSERT OR IGNORE INTO pm_board_wake_claims
                (session_id,turn_id,project_id,slice_id,wake_key)
                SELECT ?1,?2,?3,slice_id,?5 FROM pm_swarm_slices
                WHERE project_id=?3 AND slice_id=?4 AND parent_session_id=?1
                AND completion_kind='checks' AND state!='withdrawn' AND accepted_at IS NULL
                AND EXISTS(SELECT 1 FROM turns WHERE session_id=?1 AND id=?2)",
            )?;
            for mark in marks {
                for key in &mark.keys {
                    insert.execute(params![session, turn, project, mark.task_id, key])?;
                }
            }
            Ok(())
        })
    }

    pub fn settle_board_wake_claims(&self, session: &str) -> Result<bool, DbError> {
        self.with_write_tx(|tx| settle(tx, None, Some(session)))
    }
}

fn epoch_on_conn(conn: &Connection, project: &str) -> Result<i64, DbError> {
    Ok(conn
        .query_row(
            "SELECT epoch FROM pm_board_wake_state WHERE project_id=?1",
            [project],
            |r| r.get(0),
        )
        .optional()?
        .unwrap_or(0))
}
