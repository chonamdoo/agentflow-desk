use rusqlite::Connection;

pub(crate) struct OpenRoleSession {
    pub(crate) id: String,
    pub(crate) role: String,
    pub(crate) project_id: Option<String>,
}

pub(crate) fn open_role_sessions_newest_first(
    conn: &Connection,
) -> Result<Vec<OpenRoleSession>, rusqlite::Error> {
    let mut stmt = conn.prepare(
        "SELECT id, role, project_id FROM sessions \
         WHERE role IN ('orchestrator', 'pm') AND archived_at IS NULL \
         ORDER BY created_at DESC, id DESC",
    )?;
    stmt.query_map([], |r| {
        Ok(OpenRoleSession {
            id: r.get(0)?,
            role: r.get(1)?,
            project_id: r.get(2)?,
        })
    })?
    .collect()
}

pub(crate) fn open_role_session_ids_newest_first(
    conn: &Connection,
    role: &str,
    project_id: Option<&str>,
) -> Result<Vec<String>, rusqlite::Error> {
    Ok(open_role_sessions_newest_first(conn)?
        .into_iter()
        .filter(|session| session.role == role && session.project_id.as_deref() == project_id)
        .map(|session| session.id)
        .collect())
}
