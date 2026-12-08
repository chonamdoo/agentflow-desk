use crate::DbError;
use crate::migrate::DeskDb;
use std::collections::HashMap;

#[derive(Debug, Clone)]
pub struct AutomationScheduleRow {
    pub automation_id: String,
    pub project_id: String,
    pub paused: bool,
    pub skip_at: Option<String>,
    pub enabled_override: Option<bool>,
}

#[derive(Debug, Clone, Default)]
pub struct AutomationScheduleSnapshot {
    pub project_enabled: HashMap<String, bool>,
    pub schedules: HashMap<(String, String), AutomationScheduleRow>,
}

impl DeskDb {
    pub fn load_automation_schedule_snapshot(&self) -> Result<AutomationScheduleSnapshot, DbError> {
        self.with_conn(|conn| {
            let mut snap = AutomationScheduleSnapshot::default();
            {
                let mut stmt =
                    conn.prepare("SELECT project_id, enabled FROM automation_projects")?;
                let rows = stmt.query_map([], |row| {
                    let pid: String = row.get(0)?;
                    let enabled: i64 = row.get(1)?;
                    Ok((pid, enabled != 0))
                })?;
                for row in rows {
                    let (pid, enabled) = row?;
                    snap.project_enabled.insert(pid, enabled);
                }
            }
            {
                let mut stmt = conn.prepare(
                    "SELECT automation_id, project_id, paused, skip_at, enabled_override
                     FROM automation_schedules",
                )?;
                let rows = stmt.query_map([], |row| {
                    let automation_id: String = row.get(0)?;
                    let project_id: String = row.get(1)?;
                    let paused: i64 = row.get(2)?;
                    let skip_at: Option<String> = row.get(3)?;
                    let enabled_override: Option<i64> = row.get(4)?;
                    Ok(AutomationScheduleRow {
                        automation_id,
                        project_id,
                        paused: paused != 0,
                        skip_at: skip_at.filter(|s| !s.trim().is_empty()),
                        enabled_override: enabled_override.map(|v| v != 0),
                    })
                })?;
                for row in rows {
                    let entry = row?;
                    let key = (entry.automation_id.clone(), entry.project_id.clone());
                    snap.schedules.insert(key, entry);
                }
            }
            Ok(snap)
        })
    }
}
