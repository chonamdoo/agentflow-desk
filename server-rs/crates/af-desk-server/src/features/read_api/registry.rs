use std::collections::{BTreeMap, HashMap, HashSet};
use std::path::Path;

use af_desk_db::{DbError, DeskDb, ProjectRecord, ProjectionReader, SessionRecord};
use serde_json::{Value, json};

fn ambiguous() -> DbError {
    DbError::Conflict {
        code: "ambiguous_project",
        message: "Project ID and path do not identify a unique project".into(),
    }
}

fn canonical(path: &str) -> String {
    std::fs::canonicalize(path)
        .ok()
        .and_then(|p| p.into_os_string().into_string().ok())
        .unwrap_or_else(|| path.to_owned())
}

pub fn provision_missing(db: &DeskDb, projects: &[Value]) -> Result<(), DbError> {
    if projects.is_empty() {
        return Ok(());
    }
    let stored = db.list_projects(true)?;
    let mut paths = HashMap::with_capacity(stored.len());
    let ids: HashSet<_> = stored.iter().map(|p| p.id.as_str()).collect();
    for project in &stored {
        paths
            .entry(canonical(&project.path))
            .and_modify(|entry| *entry = None)
            .or_insert(Some(project));
    }
    for project in projects {
        let id = project["id"].as_str().ok_or_else(ambiguous)?;
        let path = project["path"].as_str().ok_or_else(ambiguous)?;
        if !Path::new(path).is_absolute() {
            continue;
        }
        let key = canonical(path);
        if let Some(existing) = paths.get(&key) {
            if let Some(existing) = existing
                && existing.archived_at.is_some()
                && (existing.id == id || !ids.contains(id))
            {
                db.restore_registered_project(&existing.id)?;
            }
        } else if !ids.contains(id) {
            db.create_project(&json!({"id": id, "path": path, "projectMode": "coding"}))?;
            paths.insert(key, None);
        }
    }
    Ok(())
}

#[derive(Default)]
pub struct Registry {
    pub projects: Vec<ProjectRecord>,
    public: HashMap<String, String>,
    storage: HashMap<String, String>,
}

impl Registry {
    pub fn load(db: &DeskDb, archived: bool) -> Result<Self, DbError> {
        let Some(dir) = db.data_dir() else {
            return Self::local(db, archived);
        };
        let Some(rows) = ProjectionReader::for_data_dir(dir).registered_projects()? else {
            return Self::local(db, archived);
        };
        Self::from_rows(db, rows.into_iter(), archived, true)
    }

    pub fn aliases(db: &DeskDb) -> Result<Self, DbError> {
        let Some(dir) = db.data_dir() else {
            return Ok(Self::default());
        };
        let Some(rows) = ProjectionReader::for_data_dir(dir).registered_projects()? else {
            return Ok(Self::default());
        };
        let mut registry = Self::from_rows(db, rows.into_iter(), true, false)?;
        registry.projects = Vec::new();
        Ok(registry)
    }

    pub fn cached_aliases<'a>(
        db: &DeskDb,
        cache: &'a std::cell::OnceCell<Self>,
    ) -> Result<&'a Self, DbError> {
        if let Some(view) = cache.get() {
            return Ok(view);
        }
        let loaded = Self::aliases(db)?;
        Ok(cache.get_or_init(|| loaded))
    }

    pub fn verified_public_id(db: &DeskDb, stored: &str) -> Result<Option<String>, DbError> {
        let Some(dir) = db.data_dir() else {
            return Ok(None);
        };
        let Some(rows) = ProjectionReader::for_data_dir(dir).registered_projects()? else {
            return Ok(None);
        };
        let registry = Self::from_rows(db, rows.into_iter(), true, false)?;
        if let Some(public) = registry.public.get(stored) {
            return Ok(Some(public.clone()));
        }
        Ok(registry
            .projects
            .into_iter()
            .find(|p| p.id == stored && !registry.storage.contains_key(&p.id))
            .map(|p| p.id))
    }

    fn local(db: &DeskDb, archived: bool) -> Result<Self, DbError> {
        Ok(Self {
            projects: db.list_projects(archived)?,
            ..Self::default()
        })
    }

    pub fn snapshot(db: &DeskDb, af: Option<&Value>) -> Result<Self, DbError> {
        let Some(state) = af else {
            return Self::local(db, false);
        };
        let projects = state["projects"].as_array().ok_or_else(ambiguous)?;
        let rows = projects.iter().map(|p| {
            (
                p["id"].as_str().unwrap_or_default().to_owned(),
                p["path"].as_str().unwrap_or_default().to_owned(),
            )
        });
        Self::from_rows(db, rows, false, true)
    }

    fn from_rows(
        db: &DeskDb,
        rows: impl ExactSizeIterator<Item = (String, String)>,
        archived: bool,
        include_general: bool,
    ) -> Result<Self, DbError> {
        if rows.len() == 0 {
            if !include_general {
                return Ok(Self::default());
            }
            let projects = db
                .list_projects(archived)?
                .into_iter()
                .filter(|p| p.project_mode == af_desk_db::models::ProjectMode::General)
                .collect();
            return Ok(Self {
                projects,
                ..Self::default()
            });
        }
        let stored = db.list_projects(true)?;
        let ids: HashMap<_, _> = stored
            .iter()
            .enumerate()
            .map(|(i, p)| (p.id.clone(), i))
            .collect();
        let mut paths = HashMap::new();
        for (i, p) in stored.iter().enumerate() {
            paths
                .entry(canonical(&p.path))
                .and_modify(|slot| *slot = None)
                .or_insert(Some(i));
        }
        let mut stored: Vec<_> = stored.into_iter().map(Some).collect();
        let mut result = Self {
            projects: Vec::with_capacity(rows.len()),
            ..Self::default()
        };
        for (id, path) in rows {
            let index = match paths.get(&canonical(&path)) {
                Some(Some(index)) if ids.get(&id).is_none_or(|i| i == index) => *index,
                None if !ids.contains_key(&id) => continue,
                _ => return Err(ambiguous()),
            };
            let mut project = stored[index].take().ok_or_else(ambiguous)?;
            if project.id != id {
                result.public.insert(project.id.clone(), id.clone());
                result
                    .storage
                    .insert(id.clone(), std::mem::replace(&mut project.id, id));
            }
            if archived || project.archived_at.is_none() {
                project.path = path;
                result.projects.push(project);
            }
        }
        if include_general {
            for project in stored.into_iter().flatten() {
                if project.project_mode == af_desk_db::models::ProjectMode::General
                    && (archived || project.archived_at.is_none())
                {
                    result.projects.push(project);
                }
            }
        }
        Ok(result)
    }

    pub fn register(db: &DeskDb, project: &Value) -> Result<(), DbError> {
        let id = project["id"].as_str().ok_or_else(ambiguous)?;
        let path = project["path"].as_str().ok_or_else(ambiguous)?;
        let view = Self::from_rows(
            db,
            std::iter::once((id.to_owned(), path.to_owned())),
            true,
            false,
        )?;
        match view.projects.first() {
            Some(p) if p.archived_at.is_some() => {
                db.restore_registered_project(view.storage.get(id).map_or(id, String::as_str))?;
            }
            Some(_) => {}
            None => {
                db.create_project(&json!({"id": id, "path": path, "projectMode": "coding"}))?;
            }
        }
        Ok(())
    }

    pub fn removal_id(db: &DeskDb, mut target: String) -> Result<Option<String>, DbError> {
        Self::aliases(db)?.storage_id(&mut target);
        let path = canonical(&target);
        let mut matches = db.list_projects(false)?.into_iter().filter(|p| {
            p.id == target || (Path::new(&target).is_absolute() && canonical(&p.path) == path)
        });
        let id = matches.next().map(|p| p.id);
        if matches.next().is_some() {
            return Err(ambiguous());
        }
        Ok(id)
    }

    pub fn public_rows(&self, rows: &mut [Value]) {
        for row in rows {
            if let Some(Value::String(id)) = row.get_mut("projectId") {
                self.public_id(id);
            }
        }
    }

    pub fn storage_ids(&self) -> &HashMap<String, String> {
        &self.storage
    }

    pub fn stored_id<'a>(&'a self, id: &'a str) -> &'a str {
        self.storage.get(id).map_or(id, String::as_str)
    }

    pub fn storage_id(&self, id: &mut String) {
        if let Some(stored) = self.storage.get(id) {
            id.clone_from(stored);
        }
    }

    pub fn public_id(&self, id: &mut String) {
        if let Some(public) = self.public.get(id) {
            id.clone_from(public);
        }
    }

    pub fn public_ids<'a>(&self, ids: impl Iterator<Item = &'a mut String>) {
        let ids: Vec<_> = ids.collect();
        let shown: HashSet<String> = ids
            .iter()
            .filter(|id| self.storage.contains_key(id.as_str()))
            .map(|id| id.to_string())
            .collect();
        for id in ids {
            if let Some(public) = self.public.get(id.as_str())
                && !shown.contains(public)
            {
                id.clone_from(public);
            }
        }
    }

    pub fn public_keys<T>(&self, map: &mut BTreeMap<String, T>) {
        for (stored, public) in &self.public {
            if let Some(value) = map.remove(stored) {
                map.insert(public.clone(), value);
            }
        }
    }

    pub fn session(&self, session: &mut SessionRecord) {
        if let Some(id) = &mut session.project_id
            && let Some(public) = self.public.get(id)
        {
            if session.scope.get("projectId").and_then(Value::as_str) == Some(id.as_str()) {
                session.scope["projectId"] = Value::String(public.clone());
            }
            id.clone_from(public);
        }
    }

    pub fn events(db: &DeskDb, events: &mut [af_desk_db::EventRecord]) -> Result<(), DbError> {
        let aliases = std::cell::OnceCell::new();
        Self::events_with_aliases(db, events, &aliases)
    }

    pub fn events_with_aliases(
        db: &DeskDb,
        events: &mut [af_desk_db::EventRecord],
        aliases: &std::cell::OnceCell<Self>,
    ) -> Result<(), DbError> {
        for event in events {
            let payload = &mut event.payload;
            let field = match event.event_type.as_str() {
                "project.created" | "project.updated" => "/project/id",
                "projects.reordered" => "/projectIds",
                "project.archived"
                | "project.removed"
                | "project.github_disconnected"
                | "factory.loop.updated"
                | "factory.item.updated"
                | "factory.lesson.updated"
                | "factory.digest.created"
                | "git.updated"
                | "github.updated"
                | "session.finished"
                | "session.failed"
                | "session.needs_input"
                | "issue.opened"
                | "issue.labeled"
                | "issue.commented"
                | "pr.opened"
                | "pr.merged"
                | "pr.checks_failed"
                | "pr.review_requested"
                | "recall.memory.approved"
                | "recall.memory.revoked"
                | "session.deleted" => "/projectId",
                "session.created" | "session.updated" | "session.archived" => "/session/projectId",
                "inbox.created" | "inbox.updated" => "/item/projectId",
                "artifact.created" => "/artifact/projectId",
                _ => continue,
            };
            let view = Self::cached_aliases(db, aliases)?;
            if view.public.is_empty() {
                break;
            }
            match payload.pointer_mut(field) {
                Some(Value::String(id)) => view.public_id(id),
                Some(Value::Array(ids)) if field == "/projectIds" => {
                    for value in ids {
                        if let Value::String(id) = value {
                            view.public_id(id);
                        }
                    }
                }
                _ => {}
            }
            if field == "/session/projectId" {
                for key in [
                    "/projectId",
                    "/session/scope/projectId",
                    "/originalProjectId",
                ] {
                    if let Some(Value::String(id)) = payload.pointer_mut(key) {
                        view.public_id(id);
                    }
                }
            } else if matches!(
                event.event_type.as_str(),
                "issue.opened"
                    | "issue.labeled"
                    | "issue.commented"
                    | "pr.opened"
                    | "pr.merged"
                    | "pr.checks_failed"
                    | "pr.review_requested"
            ) {
                for key in ["/issue/projectId", "/pr/projectId"] {
                    if let Some(Value::String(id)) = payload.pointer_mut(key) {
                        view.public_id(id);
                    }
                }
            }
        }
        Ok(())
    }

    pub fn project(db: &DeskDb, id: &str) -> Result<ProjectRecord, DbError> {
        let registry = Self::aliases(db)?;
        let mut project = db.get_project(registry.storage.get(id).map_or(id, String::as_str))?;
        registry.public_id(&mut project.id);
        Ok(project)
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn canonical_registration_restores_the_original_row_after_external_readd() {
        let db = DeskDb::open_in_memory(Some(&af_desk_db::test_support::migrations_dir())).unwrap();
        let path = std::env::temp_dir();
        let (project, _) = db
            .create_project(&json!({"id":"stored","path":path,"name":"Original"}))
            .unwrap();
        db.update_project(&project.id, &json!({"pinned":true}))
            .unwrap();
        let alias = json!({"id":"registered","path":path.join(".")});
        Registry::register(&db, &alias).unwrap();
        db.archive_project(&project.id).unwrap();
        provision_missing(&db, std::slice::from_ref(&alias)).unwrap();
        let view = Registry::snapshot(&db, Some(&json!({"projects":[alias]}))).unwrap();
        assert_eq!(view.projects[0].id, "registered");
        assert_eq!(view.projects[0].name, "Original");
        assert!(view.projects[0].pinned);
        assert_eq!(db.list_projects(true).unwrap().len(), 1);
        assert!(db.get_project("stored").unwrap().archived_at.is_none());
    }

    #[test]
    fn registration_cannot_redirect_an_existing_id_to_another_projects_data() {
        let db = DeskDb::open_in_memory(Some(&af_desk_db::test_support::migrations_dir())).unwrap();
        for id in ["first", "second"] {
            db.create_project(&json!({"id":id, "path":format!("/{id}")}))
                .unwrap();
        }
        let af = json!({"projects":[{"id":"first","path":"/second"}]});
        assert!(matches!(
            Registry::snapshot(&db, Some(&af)),
            Err(DbError::Conflict {
                code: "ambiguous_project",
                ..
            })
        ));
        assert_eq!(db.get_project("first").unwrap().path, "/first");
        assert_eq!(db.get_project("second").unwrap().path, "/second");
    }

    #[test]
    fn a_list_that_already_shows_the_registered_id_keeps_the_stored_one_apart() {
        let registry = Registry {
            public: HashMap::from([("stored".to_string(), "registered".to_string())]),
            storage: HashMap::from([("registered".to_string(), "stored".to_string())]),
            ..Registry::default()
        };
        let shown = |ids: &[&str]| {
            let mut ids: Vec<String> = ids.iter().map(|id| id.to_string()).collect();
            registry.public_ids(ids.iter_mut());
            ids
        };
        assert_eq!(shown(&["stored", "other"]), ["registered", "other"]);
        assert_eq!(shown(&["stored", "registered"]), ["stored", "registered"]);
    }

    #[test]
    fn verified_public_id_maps_registered_ids_and_rejects_foreign_alias_collisions() {
        let dir = std::env::temp_dir().join(format!(
            "af-registry-verified-public-id-{}",
            af_desk_db::write::new_uuid()
        ));
        let direct_path = dir.join("work-direct");
        let aliased_path = dir.join("work-aliased");
        let unregistered_path = dir.join("work-unregistered");
        std::fs::create_dir_all(&direct_path).unwrap();
        std::fs::create_dir_all(&aliased_path).unwrap();
        std::fs::create_dir_all(&unregistered_path).unwrap();

        let db = DeskDb::open(
            &dir.join("agentflow.db"),
            Some(&af_desk_db::test_support::migrations_dir()),
        )
        .unwrap();
        db.create_project(&json!({"id": "direct", "path": direct_path}))
            .unwrap();
        db.create_project(&json!({"id": "stored-b", "path": aliased_path}))
            .unwrap();
        db.create_project(&json!({"id": "unregistered", "path": unregistered_path}))
            .unwrap();

        let applied = af_desk_db::ProjectionWriter::for_data_dir(&dir)
            .apply_snapshot_value(&json!({
                "schema": "af-board/1",
                "projects": [
                    {"id": "direct", "path": direct_path, "board": {"runs": []}},
                    {"id": "deleted-a", "path": aliased_path, "board": {"runs": []}}
                ]
            }))
            .unwrap();
        assert!(applied.is_complete());

        assert_eq!(
            Registry::verified_public_id(&db, "direct").unwrap(),
            Some("direct".to_string())
        );
        assert_eq!(
            Registry::verified_public_id(&db, "stored-b").unwrap(),
            Some("deleted-a".to_string())
        );
        assert_eq!(
            Registry::verified_public_id(&db, "deleted-a").unwrap(),
            None
        );
        assert_eq!(
            Registry::verified_public_id(&db, "unregistered").unwrap(),
            None
        );
        assert_eq!(Registry::verified_public_id(&db, "missing").unwrap(), None);

        drop(db);
        let _ = std::fs::remove_dir_all(&dir);
    }

    #[test]
    fn project_mode_registry_includes_general_without_af_registration() {
        let dir = std::env::temp_dir().join(format!(
            "af-registry-general-{}",
            af_desk_db::write::new_uuid()
        ));
        let coding_path = dir.join("coding-repo");
        let general_path = dir.join("general-notes");
        let archived_general_path = dir.join("archived-notes");
        let unreg_coding_path = dir.join("unreg-coding");
        std::fs::create_dir_all(&coding_path).unwrap();
        std::fs::create_dir_all(&general_path).unwrap();
        std::fs::create_dir_all(&archived_general_path).unwrap();
        std::fs::create_dir_all(&unreg_coding_path).unwrap();

        let db = DeskDb::open(
            &dir.join("agentflow.db"),
            Some(&af_desk_db::test_support::migrations_dir()),
        )
        .unwrap();
        db.create_project(
            &json!({ "id": "p-coding", "path": coding_path, "projectMode": "coding" }),
        )
        .unwrap();
        db.create_project(
            &json!({ "id": "p-general", "path": general_path, "projectMode": "general" }),
        )
        .unwrap();
        db.create_project(
            &json!({ "id": "p-arch", "path": archived_general_path, "projectMode": "general" }),
        )
        .unwrap();
        db.archive_project("p-arch").unwrap();
        db.create_project(
            &json!({ "id": "p-unreg-code", "path": unreg_coding_path, "projectMode": "coding" }),
        )
        .unwrap();

        let empty_snap = Registry::snapshot(&db, Some(&json!({ "projects": [] }))).unwrap();
        let empty_ids: Vec<&str> = empty_snap.projects.iter().map(|p| p.id.as_str()).collect();
        assert_eq!(empty_ids, vec!["p-general"]);

        let applied = af_desk_db::ProjectionWriter::for_data_dir(&dir)
            .apply_snapshot_value(&json!({
                "schema": "af-board/1",
                "projects": [
                    { "id": "p-coding", "path": coding_path, "board": { "runs": [] } }
                ]
            }))
            .unwrap();
        assert!(applied.is_complete());

        let loaded = Registry::load(&db, false).unwrap();
        let loaded_ids: HashSet<&str> = loaded.projects.iter().map(|p| p.id.as_str()).collect();
        assert!(loaded_ids.contains("p-coding"));
        assert!(loaded_ids.contains("p-general"));
        assert!(!loaded_ids.contains("p-arch"));
        assert!(!loaded_ids.contains("p-unreg-code"));

        let loaded_arch = Registry::load(&db, true).unwrap();
        let arch_ids: HashSet<&str> = loaded_arch.projects.iter().map(|p| p.id.as_str()).collect();
        assert!(arch_ids.contains("p-arch"));

        assert_eq!(
            Registry::verified_public_id(&db, "p-general").unwrap(),
            None
        );
        assert_eq!(
            Registry::verified_public_id(&db, "p-coding").unwrap(),
            Some("p-coding".to_string())
        );

        drop(db);
        let _ = std::fs::remove_dir_all(&dir);
    }
}
