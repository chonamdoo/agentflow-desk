use std::path::PathBuf;

use af_desk_db::DeskDb;

pub(crate) fn registered_repo_root(db: &DeskDb, project_id: Option<&str>) -> Option<PathBuf> {
    let pid = project_id.map(str::trim).filter(|s| !s.is_empty())?;
    db.list_projects(false)
        .ok()?
        .into_iter()
        .find(|p| p.id == pid)
        .map(|p| PathBuf::from(p.path))
}
