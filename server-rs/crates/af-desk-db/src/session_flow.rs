use crate::migrate::DeskDb;
use af_desk_db_core::DbError;
use af_desk_db_sessions::SessionsDb;
pub use af_desk_db_sessions::session_flow::*;

impl DeskDb {
    pub fn get_session_flow(
        &self,
        session_id: &str,
        editable: bool,
        allowed_project_ids: Option<&[String]>,
    ) -> Result<SessionFlowResponse, DbError> {
        SessionsDb(&self.handle).get_session_flow(session_id, editable, allowed_project_ids)
    }

    pub fn set_session_flow(
        &self,
        session_id: &str,
        steps: &[SessionFlowStep],
        allowed_project_ids: Option<&[String]>,
    ) -> Result<(SessionFlowResponse, i64), DbError> {
        SessionsDb(&self.handle).set_session_flow(session_id, steps, allowed_project_ids)
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use chrono::{Duration, Utc};
    use serde_json::json;

    fn open_db() -> DeskDb {
        DeskDb::open_in_memory(Some(&crate::test_support::migrations_dir())).expect("open db")
    }

    fn create_test_session(db: &DeskDb, provider: &str) -> String {
        let project = db
            .create_project(&json!({ "name": "FlowProj", "path": "/tmp/flow-proj" }))
            .expect("project")
            .0;
        let (session, _) = db
            .create_session(
                &json!({ "projectId": project.id, "role": "worker", "provider": provider }),
                crate::UsageInitiatorKind::Owner,
            )
            .expect("session");
        session.id
    }

    fn add_work_item(
        db: &DeskDb,
        sid: &str,
        project_id: &str,
        id: &str,
        seq: i64,
        title: &str,
        assignee: Option<&str>,
        status: &str,
    ) {
        db.upsert_session_work_item(
            sid,
            crate::work_items::UpsertSessionWorkItemInput {
                id: Some(id.to_string()),
                project_id: Some(project_id.to_string()),
                origin_turn_seq: Some(seq),
                title: title.to_string(),
                assignee: assignee.map(|s| Some(s.to_string())),
                depends_on: None,
                verbatim_constraint: None,
                status: Some(status.to_string()),
                evidence_ref: (status == "verified_done").then(|| "commit:abc".to_string()),
                expected_revision: Some(0),
                idempotency_key: None,
                pinned: None,
                human_protected: None,
                ai_edit_allowed: None,
                actor: crate::work_items::WorkItemActor::UserHost,
            },
        )
        .expect("work item");
    }

    #[test]
    fn empty_and_single_step_return_empty_derived_flow() {
        let db = open_db();
        let sid = create_test_session(&db, "claude");
        let project_id = db
            .get_session(&sid)
            .expect("get session")
            .project_id
            .expect("project id");
        let empty = db.get_session_flow(&sid, true, None).expect("empty flow");
        assert!(empty.steps.is_empty());

        add_work_item(
            &db,
            &sid,
            &project_id,
            "wi-1",
            1,
            "원인 찾기",
            None,
            "in_progress",
        );

        let single = db.get_session_flow(&sid, true, None).expect("single flow");
        assert!(single.steps.is_empty());
    }

    #[test]
    fn derives_steps_from_work_items_delegations_and_approvals() {
        let db = open_db();
        let sid = create_test_session(&db, "claude");
        let project_id = db
            .get_session(&sid)
            .expect("get session")
            .project_id
            .expect("project id");
        let now = Utc::now();
        let future = (now + Duration::hours(1)).to_rfc3339();
        let past = (now - Duration::hours(1)).to_rfc3339();
        let created = (now - Duration::hours(2)).to_rfc3339();

        add_work_item(
            &db,
            &sid,
            &project_id,
            "wi-1",
            1,
            "로그 분석",
            Some("codex"),
            "verified_done",
        );
        add_work_item(
            &db,
            &sid,
            &project_id,
            "wi-2",
            2,
            "봇 요약",
            Some("Bot:helper"),
            "blocked",
        );
        add_work_item(
            &db,
            &sid,
            &project_id,
            "wi-3",
            3,
            "봇 검증",
            Some("BOT:reviewer"),
            "open",
        );

        let (child, _) = db
            .create_session(
                &json!({
                    "projectId": project_id,
                    "role": "worker",
                    "parentSessionId": sid,
                    "provider": "codex",
                    "title": "코드 검토"
                }),
                crate::UsageInitiatorKind::Owner,
            )
            .expect("child");
        db.handle()
            .with_conn(|conn| {
                conn.execute(
                    "UPDATE sessions SET status = 'running' WHERE id = ?1",
                    [&child.id],
                )?;
                conn.execute(
                    "INSERT INTO session_tool_approvals (
                        approval_id, session_id, turn_id, provider, request_id,
                        tool_name, tool_input_json, risk_level, action_hash,
                        status, created_at, expires_at
                    ) VALUES (?1, ?2, 't-1', 'claude', 'r-1', 'git_push', '{}', 'high', ?3, 'pending', ?4, ?5)",
                    rusqlite::params!["appr-1", &sid, "a".repeat(64), &created, &future],
                )?;
                conn.execute(
                    "INSERT INTO session_tool_approvals (
                        approval_id, session_id, turn_id, provider, request_id,
                        tool_name, tool_input_json, risk_level, action_hash,
                        status, created_at, expires_at
                    ) VALUES (?1, ?2, 't-2', 'claude', 'r-2', 'rm_rf', '{}', 'high', ?3, 'pending', ?4, ?5)",
                    rusqlite::params!["appr-expired", &sid, "b".repeat(64), &created, &past],
                )?;
                Ok(())
            })
            .expect("seed child and approvals");

        let flow = db
            .get_session_flow(&sid, false, None)
            .expect("derived flow");
        assert!(!flow.editable);
        assert_eq!(flow.steps.len(), 5);
        assert_eq!(flow.steps[0].id, "wi-1");
        assert_eq!(flow.steps[0].status, SessionFlowStepStatus::Done);
        assert_eq!(flow.steps[0].owner_kind, SessionFlowOwnerKind::Provider);
        assert_eq!(flow.steps[0].provider_id.as_deref(), Some("codex"));
        assert_eq!(flow.steps[1].id, "wi-2");
        assert_eq!(flow.steps[1].status, SessionFlowStepStatus::Failed);
        assert_eq!(flow.steps[1].owner_kind, SessionFlowOwnerKind::Bot);
        assert_eq!(flow.steps[1].owner_name, "helper");
        assert_eq!(flow.steps[2].id, "wi-3");
        assert_eq!(flow.steps[2].owner_kind, SessionFlowOwnerKind::Bot);
        assert_eq!(flow.steps[2].owner_name, "reviewer");
        assert_eq!(flow.steps[3].label, "코드 검토");
        assert_eq!(flow.steps[3].status, SessionFlowStepStatus::Active);
        assert_eq!(flow.steps[4].id, "approval-appr-1");
        assert_eq!(flow.steps[4].status, SessionFlowStepStatus::WaitingHuman);
        assert_eq!(flow.steps[4].owner_kind, SessionFlowOwnerKind::Human);
        assert_eq!(flow.steps[4].owner_name, "나");
    }

    #[test]
    fn excludes_archived_fork_and_side_chat_children() {
        let db = open_db();
        let sid = create_test_session(&db, "claude");
        let project_id = db
            .get_session(&sid)
            .expect("get session")
            .project_id
            .expect("project id");

        add_work_item(
            &db,
            &sid,
            &project_id,
            "wi-1",
            1,
            "시작",
            None,
            "in_progress",
        );

        let (kept, _) = db
            .create_session(
                &json!({
                    "projectId": project_id,
                    "role": "worker",
                    "parentSessionId": sid,
                    "provider": "codex",
                    "title": "위임 작업"
                }),
                crate::UsageInitiatorKind::Owner,
            )
            .expect("kept child");
        let (archived, _) = db
            .create_session(
                &json!({
                    "projectId": project_id,
                    "role": "worker",
                    "parentSessionId": sid,
                    "provider": "codex",
                    "title": "보관된 자식"
                }),
                crate::UsageInitiatorKind::Owner,
            )
            .expect("archived child");
        let (forked, _) = db
            .create_session(
                &json!({
                    "projectId": project_id,
                    "role": "worker",
                    "parentSessionId": sid,
                    "provider": "codex",
                    "title": "포크 자식"
                }),
                crate::UsageInitiatorKind::Owner,
            )
            .expect("fork child");
        let (side_chat, _) = db
            .create_session(
                &json!({
                    "projectId": project_id,
                    "role": "worker",
                    "parentSessionId": sid,
                    "provider": "codex",
                    "title": "곁대화 자식"
                }),
                crate::UsageInitiatorKind::Owner,
            )
            .expect("side chat child");

        db.set_session_archived(&archived.id, true)
            .expect("archive child");
        db.handle()
            .with_conn(|conn| {
                conn.execute(
                    "UPDATE sessions SET forked_from = ?1 WHERE id = ?2",
                    rusqlite::params![
                        json!({ "sessionId": &sid, "kind": "fork" }).to_string(),
                        &forked.id
                    ],
                )?;
                conn.execute(
                    "UPDATE sessions SET forked_from = ?1 WHERE id = ?2",
                    rusqlite::params![
                        json!({ "sessionId": &sid, "kind": "side_chat" }).to_string(),
                        &side_chat.id
                    ],
                )?;
                Ok(())
            })
            .expect("mark fork and side_chat");

        let flow = db.get_session_flow(&sid, true, None).expect("flow");
        assert_eq!(flow.steps.len(), 2);
        assert_eq!(flow.steps[0].id, "wi-1");
        assert_eq!(flow.steps[1].id, format!("delegation-{}", kept.id));
    }

    #[test]
    fn derives_waiting_human_from_unchecked_ready_human_checks() {
        let db = open_db();
        let sid = create_test_session(&db, "claude");
        let project_id = db
            .get_session(&sid)
            .expect("get session")
            .project_id
            .expect("project id");
        let now = Utc::now().to_rfc3339();

        add_work_item(
            &db,
            &sid,
            &project_id,
            "wi-1",
            1,
            "구현",
            None,
            "verified_done",
        );

        db.handle()
            .with_conn(|conn| {
                conn.execute(
                    "INSERT INTO session_human_check_requests (
                        id, session_id, kind, request_id, list_id, status, created_at, updated_at
                    ) VALUES ('req-waiting', ?1, 'list', 'r-wait', NULL, 'waiting', ?2, ?2)",
                    rusqlite::params![&sid, &now],
                )?;
                Ok(())
            })
            .expect("waiting list request");

        let waiting_only = db.get_session_flow(&sid, true, None).expect("waiting only");
        assert!(waiting_only.steps.is_empty());

        db.handle()
            .with_conn(|conn| {
                conn.execute(
                    "INSERT INTO session_human_check_requests (
                        id, session_id, kind, request_id, list_id, status, created_at, updated_at, completed_at
                    ) VALUES ('req-ready', ?1, 'list', 'r-ready', 'list-1', 'ready', ?2, ?2, ?2)",
                    rusqlite::params![&sid, &now],
                )?;
                conn.execute(
                    "INSERT INTO session_human_checks (
                        id, session_id, list_id, list_seq, request_row_id, position, question, created_at
                    ) VALUES ('chk-1', ?1, 'list-1', 1, 'req-ready', 0, '버튼이\n보이나요?', ?2)",
                    rusqlite::params![&sid, &now],
                )?;
                Ok(())
            })
            .expect("ready list with unchecked item");

        let with_check = db.get_session_flow(&sid, true, None).expect("with check");
        assert_eq!(with_check.steps.len(), 2);
        assert_eq!(with_check.steps[1].id, "human-check-chk-1");
        assert_eq!(with_check.steps[1].label, "버튼이 보이나요?");
        assert_eq!(
            with_check.steps[1].status,
            SessionFlowStepStatus::WaitingHuman
        );
        assert_eq!(with_check.steps[1].owner_kind, SessionFlowOwnerKind::Human);
        assert_eq!(with_check.steps[1].owner_name, "나");

        db.handle()
            .with_conn(|conn| {
                conn.execute(
                    "INSERT INTO session_human_check_results (
                        id, session_id, check_id, result, approved_by, approved_by_kind, created_at
                    ) VALUES ('res-1', ?1, 'chk-1', 'matches', 'owner', 'desktop_owner', ?2)",
                    rusqlite::params![&sid, &now],
                )?;
                Ok(())
            })
            .expect("check result");

        let after_check = db.get_session_flow(&sid, true, None).expect("after check");
        assert!(after_check.steps.is_empty());
    }

    #[test]
    fn sanitizes_derived_control_chars_and_empty_child_title_for_round_trip() {
        let db = open_db();
        let sid = create_test_session(&db, "claude");
        let project_id = db
            .get_session(&sid)
            .expect("get session")
            .project_id
            .expect("project id");

        add_work_item(
            &db,
            &sid,
            &project_id,
            "wi-1",
            1,
            "첫줄\n둘째줄\t셋째줄\r!",
            Some("codex\n"),
            "in_progress",
        );

        let (child, _) = db
            .create_session(
                &json!({
                    "projectId": project_id,
                    "role": "worker",
                    "parentSessionId": sid,
                    "provider": "codex",
                    "title": ""
                }),
                crate::UsageInitiatorKind::Owner,
            )
            .expect("child");
        db.handle()
            .with_conn(|conn| {
                conn.execute(
                    "UPDATE sessions SET title = ' \n\t ', role = '', provider = '' WHERE id = ?1",
                    [&child.id],
                )?;
                Ok(())
            })
            .expect("clear child fields");

        let flow = db.get_session_flow(&sid, true, None).expect("flow");
        assert_eq!(flow.steps.len(), 2);
        assert_eq!(flow.steps[0].label, "첫줄 둘째줄 셋째줄 !");
        assert_eq!(flow.steps[0].owner_name, "codex");
        assert_eq!(flow.steps[1].label, "작업");
        assert_eq!(flow.steps[1].owner_name, "agent");

        let (saved, _) = db
            .set_session_flow(&sid, &flow.steps, None)
            .expect("round-trip patch succeeds");
        assert_eq!(saved.steps, flow.steps);
    }

    #[test]
    fn archived_session_and_project_are_read_only() {
        let db = open_db();
        let sid = create_test_session(&db, "claude");
        db.set_session_archived(&sid, true)
            .expect("archive session");
        let flow = db.get_session_flow(&sid, true, None).expect("archived get");
        assert!(!flow.editable);
        let err = db
            .set_session_flow(&sid, &[], None)
            .expect_err("archived patch");
        assert!(matches!(
            err,
            DbError::Conflict {
                code: "session_archived",
                ..
            }
        ));

        let sid2 = create_test_session(&db, "claude");
        let proj2 = db
            .get_session(&sid2)
            .expect("get session 2")
            .project_id
            .expect("project id 2");
        db.handle()
            .with_conn(|conn| {
                conn.execute(
                    "UPDATE projects SET archived_at = ?1 WHERE id = ?2",
                    rusqlite::params![Utc::now().to_rfc3339(), &proj2],
                )?;
                Ok(())
            })
            .expect("archive project");
        let flow2 = db
            .get_session_flow(&sid2, true, None)
            .expect("archived project get");
        assert!(!flow2.editable);
        let err2 = db
            .set_session_flow(&sid2, &[], None)
            .expect_err("archived project patch");
        assert!(matches!(
            err2,
            DbError::Conflict {
                code: "session_archived",
                ..
            }
        ));
    }

    #[test]
    fn persisted_steps_override_derived_and_cascade_on_purge() {
        let db = open_db();
        let sid = create_test_session(&db, "claude");
        let custom = vec![
            SessionFlowStep {
                id: "s-2".to_string(),
                label: "검증".to_string(),
                status: SessionFlowStepStatus::WaitingHuman,
                owner_kind: SessionFlowOwnerKind::Human,
                owner_name: "나".to_string(),
                provider_id: None,
            },
            SessionFlowStep {
                id: "s-1".to_string(),
                label: "원인 찾기".to_string(),
                status: SessionFlowStepStatus::Done,
                owner_kind: SessionFlowOwnerKind::Provider,
                owner_name: "claude".to_string(),
                provider_id: Some("claude".to_string()),
            },
        ];
        let (saved, seq) = db.set_session_flow(&sid, &custom, None).expect("save flow");
        assert!(seq > 0);
        assert_eq!(saved.steps, custom);

        let loaded = db.get_session_flow(&sid, true, None).expect("load flow");
        assert_eq!(loaded.steps, custom);

        let too_many: Vec<SessionFlowStep> = (0..=MAX_SESSION_FLOW_STEPS)
            .map(|i| SessionFlowStep {
                id: format!("s-{i}"),
                label: "단계".to_string(),
                status: SessionFlowStepStatus::Pending,
                owner_kind: SessionFlowOwnerKind::Provider,
                owner_name: "claude".to_string(),
                provider_id: Some("claude".to_string()),
            })
            .collect();
        let err = db
            .set_session_flow(&sid, &too_many, None)
            .expect_err("too many");
        assert!(matches!(
            err,
            DbError::InvalidInput {
                code: "too_many_flow_steps",
                ..
            }
        ));

        let dup = vec![custom[0].clone(), custom[0].clone()];
        let err = db.set_session_flow(&sid, &dup, None).expect_err("dup id");
        assert!(matches!(
            err,
            DbError::InvalidInput {
                code: "duplicate_flow_step_id",
                ..
            }
        ));

        let bad_label = vec![SessionFlowStep {
            label: "   ".to_string(),
            ..custom[0].clone()
        }];
        let err = db
            .set_session_flow(&sid, &bad_label, None)
            .expect_err("empty label");
        assert!(matches!(
            err,
            DbError::InvalidInput {
                code: "invalid_flow_step_label",
                ..
            }
        ));

        db.handle()
            .with_conn(|conn| {
                conn.execute("DELETE FROM sessions WHERE id = ?1", [&sid])?;
                let remaining: i64 = conn.query_row(
                    "SELECT COUNT(*) FROM session_flows WHERE session_id = ?1",
                    [&sid],
                    |row| row.get(0),
                )?;
                assert_eq!(remaining, 0);
                Ok(())
            })
            .expect("cascade delete");
    }

    #[test]
    fn persisted_scope_filter_blocks_dedup_suffix_truncated_and_empty_scope() {
        let db = open_db();
        let project_a = db
            .create_project(&json!({ "name": "ScopeA", "path": "/tmp/scope-a" }))
            .expect("project a")
            .0;
        let project_b = db
            .create_project(&json!({ "name": "ScopeB", "path": "/tmp/scope-b" }))
            .expect("project b")
            .0;
        let (parent, _) = db
            .create_session(
                &json!({ "projectId": project_a.id, "role": "worker", "provider": "claude" }),
                crate::UsageInitiatorKind::Owner,
            )
            .expect("parent");
        let (foreign_child, _) = db
            .create_session(
                &json!({
                    "projectId": project_b.id,
                    "role": "worker",
                    "parentSessionId": parent.id,
                    "provider": "codex",
                    "title": "외부 자식"
                }),
                crate::UsageInitiatorKind::Owner,
            )
            .expect("foreign child");
        let (allowed_child, _) = db
            .create_session(
                &json!({
                    "projectId": project_a.id,
                    "role": "worker",
                    "parentSessionId": parent.id,
                    "provider": "codex",
                    "title": "허용 자식"
                }),
                crate::UsageInitiatorKind::Owner,
            )
            .expect("allowed child");
        let long_foreign_id = format!("foreign-{}", "x".repeat(64));
        db.handle()
            .with_conn(|conn| {
                conn.execute(
                    "UPDATE sessions SET project_id = ?1 WHERE id = ?2",
                    [&project_b.id, &foreign_child.id],
                )?;
                conn.execute(
                    "INSERT INTO sessions (
                        id, project_id, parent_session_id, role, started_by, purpose,
                        work_key, scope, provider, autonomy, status, cwd, title,
                        created_at, updated_at
                    ) VALUES (
                        ?1, ?2, ?3, 'worker', 'user', 'work_task',
                        ?1, 'write', 'codex', 'standard', 'idle', '/tmp/scope-b', '긴 외부 자식',
                        ?4, ?4
                    )",
                    rusqlite::params![
                        &long_foreign_id,
                        &project_b.id,
                        &parent.id,
                        Utc::now().to_rfc3339()
                    ],
                )?;
                Ok(())
            })
            .expect("seed foreign children");
        let truncated_delegation_id: String = format!("delegation-{long_foreign_id}")
            .chars()
            .take(MAX_SESSION_FLOW_STEP_ID_LEN)
            .collect();
        let persisted = vec![
            SessionFlowStep {
                id: format!("delegation-{}-2", foreign_child.id),
                label: "중복 접미사 비밀".to_string(),
                status: SessionFlowStepStatus::Active,
                owner_kind: SessionFlowOwnerKind::Provider,
                owner_name: "codex".to_string(),
                provider_id: Some("codex".to_string()),
            },
            SessionFlowStep {
                id: truncated_delegation_id,
                label: "긴 아이디 비밀".to_string(),
                status: SessionFlowStepStatus::Pending,
                owner_kind: SessionFlowOwnerKind::Provider,
                owner_name: "codex".to_string(),
                provider_id: Some("codex".to_string()),
            },
            SessionFlowStep {
                id: format!("delegation-{}", allowed_child.id),
                label: "허용 자식".to_string(),
                status: SessionFlowStepStatus::Done,
                owner_kind: SessionFlowOwnerKind::Provider,
                owner_name: "codex".to_string(),
                provider_id: Some("codex".to_string()),
            },
        ];
        db.set_session_flow(&parent.id, &persisted, None)
            .expect("owner save");

        let scoped = db
            .get_session_flow(&parent.id, true, Some(std::slice::from_ref(&project_a.id)))
            .expect("scoped get");
        assert!(!scoped.editable);
        assert_eq!(scoped.steps.len(), 1);
        assert_eq!(
            scoped.steps[0].id,
            format!("delegation-{}", allowed_child.id)
        );

        let empty_scope = db
            .get_session_flow(&parent.id, true, Some(&[]))
            .expect("empty scope get");
        assert!(!empty_scope.editable);
        assert!(empty_scope.steps.is_empty());

        db.set_session_flow(&parent.id, &[], None)
            .expect("owner clear");
        let err = db
            .set_session_flow(
                &parent.id,
                &persisted[..1],
                Some(std::slice::from_ref(&project_a.id)),
            )
            .expect_err("reject dedup suffix foreign step");
        assert!(matches!(
            err,
            DbError::Forbidden {
                code: "flow_step_out_of_scope",
                ..
            }
        ));
    }

    #[test]
    fn scoped_step_id_allowlist_blocks_non_child_dedup_truncated_and_unknown() {
        let db = open_db();
        let project_a = db
            .create_project(&json!({ "name": "AllowA", "path": "/tmp/allow-a" }))
            .expect("project a")
            .0;
        let project_b = db
            .create_project(&json!({ "name": "AllowB", "path": "/tmp/allow-b" }))
            .expect("project b")
            .0;
        let (parent, _) = db
            .create_session(
                &json!({ "projectId": project_a.id, "role": "worker", "provider": "claude" }),
                crate::UsageInitiatorKind::Owner,
            )
            .expect("parent");
        let (allowed_other, _) = db
            .create_session(
                &json!({ "projectId": project_a.id, "role": "worker", "provider": "codex" }),
                crate::UsageInitiatorKind::Owner,
            )
            .expect("allowed other");
        let (non_child_foreign, _) = db
            .create_session(
                &json!({ "projectId": project_b.id, "role": "worker", "provider": "codex" }),
                crate::UsageInitiatorKind::Owner,
            )
            .expect("non-child foreign");
        let long_non_child_foreign = format!("nonchild-foreign-{}", "z".repeat(64));
        db.handle()
            .with_conn(|conn| {
                conn.execute(
                    "INSERT INTO sessions (
                        id, project_id, parent_session_id, role, started_by, purpose,
                        work_key, scope, provider, autonomy, status, cwd, title,
                        created_at, updated_at
                    ) VALUES (
                        ?1, ?2, NULL, 'worker', 'user', 'work_task',
                        ?1, 'write', 'codex', 'standard', 'idle', '/tmp/allow-b', '긴 비자식 외부 세션',
                        ?3, ?3
                    )",
                    rusqlite::params![
                        &long_non_child_foreign,
                        &project_b.id,
                        Utc::now().to_rfc3339()
                    ],
                )?;
                Ok(())
            })
            .expect("seed long non-child foreign");

        let make_step = |id: String, label: &str| SessionFlowStep {
            id,
            label: label.to_string(),
            status: SessionFlowStepStatus::Pending,
            owner_kind: SessionFlowOwnerKind::Provider,
            owner_name: "codex".to_string(),
            provider_id: Some("codex".to_string()),
        };
        let trunc_deleg: String = format!("delegation-{long_non_child_foreign}")
            .chars()
            .take(MAX_SESSION_FLOW_STEP_ID_LEN)
            .collect();
        let trunc_deleg_dedup = format!(
            "{}-2",
            format!("delegation-{long_non_child_foreign}")
                .chars()
                .take(MAX_SESSION_FLOW_STEP_ID_LEN - 2)
                .collect::<String>()
        );
        let trunc_child: String = format!("child:{long_non_child_foreign}")
            .chars()
            .take(MAX_SESSION_FLOW_STEP_ID_LEN)
            .collect();
        let trunc_child_dedup = format!(
            "{}-2",
            format!("child:{long_non_child_foreign}")
                .chars()
                .take(MAX_SESSION_FLOW_STEP_ID_LEN - 2)
                .collect::<String>()
        );

        let blocked_steps = vec![
            make_step(
                format!("child:{}-2", non_child_foreign.id),
                "비밀 비자식 child dedup",
            ),
            make_step(
                format!("delegation-{}-2", non_child_foreign.id),
                "비밀 비자식 delegation dedup",
            ),
            make_step(trunc_deleg, "비밀 긴 비자식 delegation"),
            make_step(trunc_deleg_dedup, "비밀 긴 비자식 delegation dedup"),
            make_step(trunc_child, "비밀 긴 비자식 child"),
            make_step(trunc_child_dedup, "비밀 긴 비자식 child dedup"),
            make_step("child:unknown-999".to_string(), "미확인 child"),
            make_step("delegation-unknown-999".to_string(), "미확인 delegation"),
        ];
        let allowed_steps = vec![
            make_step(format!("child:{}-2", allowed_other.id), "허용 세션 dedup"),
            SessionFlowStep {
                id: "step-custom-1".to_string(),
                label: "수동 단계".to_string(),
                status: SessionFlowStepStatus::Active,
                owner_kind: SessionFlowOwnerKind::Human,
                owner_name: "나".to_string(),
                provider_id: None,
            },
        ];
        let mut combined = blocked_steps.clone();
        combined.extend(allowed_steps.clone());
        db.set_session_flow(&parent.id, &combined, None)
            .expect("owner save");

        let scope = std::slice::from_ref(&project_a.id);
        let scoped = db
            .get_session_flow(&parent.id, true, Some(scope))
            .expect("scoped get");
        assert!(!scoped.editable);
        assert_eq!(scoped.steps, allowed_steps);

        let owner = db
            .get_session_flow(&parent.id, true, None)
            .expect("owner get");
        assert!(owner.editable);
        assert_eq!(owner.steps.len(), combined.len());

        db.set_session_flow(&parent.id, &[], None)
            .expect("owner clear");

        for step in &blocked_steps {
            let err = db
                .set_session_flow(&parent.id, std::slice::from_ref(step), Some(scope))
                .expect_err("must block out-of-scope or unresolved step");
            match err {
                DbError::Forbidden { code, message } => {
                    assert_eq!(code, "flow_step_out_of_scope");
                    assert!(!message.contains(&non_child_foreign.id));
                    assert!(!message.contains(&long_non_child_foreign));
                    assert!(!message.contains("unknown-999"));
                }
                other => panic!("unexpected error: {other:?}"),
            }
        }

        let (saved, _) = db
            .set_session_flow(&parent.id, &allowed_steps, Some(scope))
            .expect("scoped save allowed steps");
        assert!(saved.editable);
        assert_eq!(saved.steps, allowed_steps);

        let (refetched, _) = db
            .get_session_flow(&parent.id, true, Some(scope))
            .map(|resp| (resp.editable, resp.steps))
            .expect("refetch allowed steps");
        assert!(refetched);
    }

    #[test]
    fn scoped_flow_blocks_whitespace_ids_symmetric_prefixes_derived_work_items_and_empty_reserved()
    {
        let db = open_db();
        let project_a = db
            .create_project(&json!({ "name": "WsA", "path": "/tmp/ws-a" }))
            .expect("project a")
            .0;
        let project_b = db
            .create_project(&json!({ "name": "WsB", "path": "/tmp/ws-b" }))
            .expect("project b")
            .0;
        let (parent, _) = db
            .create_session(
                &json!({ "projectId": project_a.id, "role": "worker", "provider": "claude" }),
                crate::UsageInitiatorKind::Owner,
            )
            .expect("parent");
        db.create_session(
            &json!({ "id": "collide-x", "projectId": project_a.id, "role": "worker", "provider": "codex" }),
            crate::UsageInitiatorKind::Owner,
        )
        .expect("allowed plain");
        let (allowed_space, _) = db
            .create_session(
                &json!({ "id": "foreign a", "projectId": project_a.id, "role": "worker", "provider": "codex" }),
                crate::UsageInitiatorKind::Owner,
            )
            .expect("allowed space");
        let (foreign_lead_space, _) = db
            .create_session(
                &json!({ "id": " collide-x", "projectId": project_b.id, "role": "worker", "provider": "codex" }),
                crate::UsageInitiatorKind::Owner,
            )
            .expect("foreign lead space");
        db.create_session(
            &json!({ "id": "foreign  a", "projectId": project_b.id, "role": "worker", "provider": "codex" }),
            crate::UsageInitiatorKind::Owner,
        )
        .expect("foreign double space");
        let (foreign_sym, _) = db
            .create_session(
                &json!({ "id": "sym-root", "projectId": project_b.id, "role": "worker", "provider": "codex" }),
                crate::UsageInitiatorKind::Owner,
            )
            .expect("foreign sym");
        let (allowed_sym_dedup, _) = db
            .create_session(
                &json!({ "id": "sym-root-2", "projectId": project_a.id, "role": "worker", "provider": "codex" }),
                crate::UsageInitiatorKind::Owner,
            )
            .expect("allowed sym dedup");

        add_work_item(
            &db,
            &parent.id,
            &project_a.id,
            &format!("child:{}", foreign_sym.id),
            1,
            "비밀 자식 작업",
            None,
            "in_progress",
        );
        add_work_item(
            &db,
            &parent.id,
            &project_a.id,
            &format!("delegation-{}", foreign_lead_space.id.trim()),
            2,
            "비밀 위임 작업",
            None,
            "open",
        );
        add_work_item(
            &db,
            &parent.id,
            &project_a.id,
            "wi-safe",
            3,
            "허용 작업",
            None,
            "in_progress",
        );

        let scope = std::slice::from_ref(&project_a.id);
        let derived_scoped = db
            .get_session_flow(&parent.id, true, Some(scope))
            .expect("derived scoped get");
        assert!(!derived_scoped.editable);
        assert_eq!(derived_scoped.steps.len(), 1);
        assert_eq!(derived_scoped.steps[0].id, "wi-safe");
        assert_eq!(derived_scoped.steps[0].label, "허용 작업");

        let make_step = |id: &str, label: &str| SessionFlowStep {
            id: id.to_string(),
            label: label.to_string(),
            status: SessionFlowStepStatus::Pending,
            owner_kind: SessionFlowOwnerKind::Provider,
            owner_name: "codex".to_string(),
            provider_id: Some("codex".to_string()),
        };
        let blocked = vec![
            make_step(
                &format!("child:{}", foreign_lead_space.id),
                "공백 충돌 child",
            ),
            make_step(
                &format!("delegation-{}", foreign_lead_space.id),
                "공백 충돌 delegation",
            ),
            make_step(
                &format!("child:{}", allowed_space.id),
                "이중 공백 충돌 child",
            ),
            make_step(
                &format!("delegation-{}", allowed_space.id),
                "이중 공백 충돌 delegation",
            ),
            make_step(
                &format!("child: {}", allowed_sym_dedup.id),
                "대칭 충돌 child",
            ),
            make_step(
                &format!("delegation- {}", allowed_sym_dedup.id),
                "대칭 충돌 delegation",
            ),
            make_step("child:", "빈 child"),
            make_step("child:   ", "공백 child"),
            make_step("delegation-", "빈 delegation"),
            make_step("delegation-   ", "공백 delegation"),
        ];
        let manual_step = SessionFlowStep {
            id: "step-custom-1".to_string(),
            label: "수동 단계".to_string(),
            status: SessionFlowStepStatus::Active,
            owner_kind: SessionFlowOwnerKind::Human,
            owner_name: "나".to_string(),
            provider_id: None,
        };
        db.handle()
            .with_conn(|conn| {
                let mut raw_steps = blocked.clone();
                raw_steps.push(manual_step.clone());
                let json_str = serde_json::to_string(&raw_steps)?;
                conn.execute(
                    "INSERT INTO session_flows (session_id, steps_json)
                     VALUES (?1, ?2)
                     ON CONFLICT(session_id) DO UPDATE SET steps_json = excluded.steps_json",
                    rusqlite::params![&parent.id, &json_str],
                )?;
                Ok(())
            })
            .expect("seed raw persisted steps");

        let scoped_get = db
            .get_session_flow(&parent.id, true, Some(scope))
            .expect("scoped persisted get");
        assert!(!scoped_get.editable);
        assert_eq!(scoped_get.steps, vec![manual_step.clone()]);

        let empty_scope_get = db
            .get_session_flow(&parent.id, true, Some(&[]))
            .expect("empty scope get");
        assert!(!empty_scope_get.editable);
        assert_eq!(empty_scope_get.steps, vec![manual_step.clone()]);

        db.set_session_flow(&parent.id, &[], None)
            .expect("owner clear");

        for step in &blocked {
            let err = db
                .set_session_flow(&parent.id, std::slice::from_ref(step), Some(scope))
                .expect_err("must block step for scope");
            assert!(
                matches!(
                    err,
                    DbError::Forbidden {
                        code: "flow_step_out_of_scope",
                        ..
                    }
                ),
                "step '{}' unexpected err: {err:?}",
                step.id
            );
        }

        for empty_reserved in ["child:", "child:   ", "delegation-", "delegation-   "] {
            let step = make_step(empty_reserved, "빈 예약 접두사");
            let err = db
                .set_session_flow(&parent.id, std::slice::from_ref(&step), Some(&[]))
                .expect_err("must block empty reserved prefix even for empty scope");
            assert!(matches!(
                err,
                DbError::Forbidden {
                    code: "flow_step_out_of_scope",
                    ..
                }
            ));
        }

        let (empty_saved, _) = db
            .set_session_flow(&parent.id, std::slice::from_ref(&manual_step), Some(&[]))
            .expect("manual step passes empty scope");
        assert!(empty_saved.editable);
        assert_eq!(empty_saved.steps, vec![manual_step]);
    }

    #[test]
    fn scoped_flow_blocks_blank_foreign_session_dedup_collision() {
        let db = open_db();
        let project_a = db
            .create_project(&json!({ "name": "BlankA", "path": "/tmp/blank-a" }))
            .expect("project a")
            .0;
        let project_b = db
            .create_project(&json!({ "name": "BlankB", "path": "/tmp/blank-b" }))
            .expect("project b")
            .0;
        let (parent, _) = db
            .create_session(
                &json!({ "projectId": project_a.id, "role": "worker", "provider": "claude" }),
                crate::UsageInitiatorKind::Owner,
            )
            .expect("parent");
        db.create_session(
            &json!({ "id": " ", "projectId": project_b.id, "role": "worker", "provider": "codex" }),
            crate::UsageInitiatorKind::Owner,
        )
        .expect("foreign blank session");
        db.create_session(
            &json!({ "id": "-2", "projectId": project_a.id, "role": "worker", "provider": "codex" }),
            crate::UsageInitiatorKind::Owner,
        )
        .expect("allowed dash two session");

        let make_step = |id: &str, label: &str| SessionFlowStep {
            id: id.to_string(),
            label: label.to_string(),
            status: SessionFlowStepStatus::Pending,
            owner_kind: SessionFlowOwnerKind::Provider,
            owner_name: "codex".to_string(),
            provider_id: Some("codex".to_string()),
        };
        let colliding = vec![
            make_step("delegation--2", "충돌 위임"),
            make_step("child:-2", "충돌 자식"),
            make_step("delegation- -2", "공백 충돌 위임"),
        ];
        let manual = SessionFlowStep {
            id: "step-safe".to_string(),
            label: "안전 단계".to_string(),
            status: SessionFlowStepStatus::Active,
            owner_kind: SessionFlowOwnerKind::Human,
            owner_name: "나".to_string(),
            provider_id: None,
        };
        db.handle()
            .with_conn(|conn| {
                let mut rows = colliding.clone();
                rows.push(manual.clone());
                let json_str = serde_json::to_string(&rows)?;
                conn.execute(
                    "INSERT INTO session_flows (session_id, steps_json)
                     VALUES (?1, ?2)
                     ON CONFLICT(session_id) DO UPDATE SET steps_json = excluded.steps_json",
                    rusqlite::params![&parent.id, &json_str],
                )?;
                Ok(())
            })
            .expect("seed raw colliding steps");

        let scope = std::slice::from_ref(&project_a.id);
        let scoped_get = db
            .get_session_flow(&parent.id, true, Some(scope))
            .expect("scoped get");
        assert!(!scoped_get.editable);
        assert_eq!(scoped_get.steps, vec![manual]);

        db.set_session_flow(&parent.id, &[], None)
            .expect("owner clear");

        for step in &colliding {
            let err = db
                .set_session_flow(&parent.id, std::slice::from_ref(step), Some(scope))
                .expect_err("must reject colliding dedup step");
            assert!(
                matches!(
                    err,
                    DbError::Forbidden {
                        code: "flow_step_out_of_scope",
                        ..
                    }
                ),
                "step '{}' unexpected err: {err:?}",
                step.id
            );
        }
    }

    #[test]
    fn scoped_patch_rejects_overwriting_hidden_unpersisted_derived_flow() {
        let db = open_db();
        let project_a = db
            .create_project(&json!({ "name": "DerivA", "path": "/tmp/deriv-a" }))
            .expect("project a")
            .0;
        let project_b = db
            .create_project(&json!({ "name": "DerivB", "path": "/tmp/deriv-b" }))
            .expect("project b")
            .0;
        let scope = std::slice::from_ref(&project_a.id);

        let (parent_child_case, _) = db
            .create_session(
                &json!({ "projectId": project_a.id, "role": "worker", "provider": "claude" }),
                crate::UsageInitiatorKind::Owner,
            )
            .expect("parent child case");
        add_work_item(
            &db,
            &parent_child_case.id,
            &project_a.id,
            "wi-child-case",
            1,
            "허용 작업",
            None,
            "in_progress",
        );
        let (foreign_child, _) = db
            .create_session(
                &json!({
                    "projectId": project_b.id,
                    "role": "worker",
                    "parentSessionId": parent_child_case.id,
                    "provider": "codex",
                    "title": "외부 자식"
                }),
                crate::UsageInitiatorKind::Owner,
            )
            .expect("foreign child");

        let scoped_child_get = db
            .get_session_flow(&parent_child_case.id, true, Some(scope))
            .expect("scoped child get");
        assert!(!scoped_child_get.editable);
        assert_eq!(scoped_child_get.steps.len(), 1);
        assert_eq!(scoped_child_get.steps[0].id, "wi-child-case");

        let err_child = db
            .set_session_flow(&parent_child_case.id, &[], Some(scope))
            .expect_err("must reject overriding hidden derived child flow");
        assert!(matches!(
            err_child,
            DbError::Forbidden {
                code: "flow_contains_out_of_scope_steps",
                ..
            }
        ));
        let owner_child_after = db
            .get_session_flow(&parent_child_case.id, true, None)
            .expect("owner child after");
        assert_eq!(owner_child_after.steps.len(), 2);
        assert_eq!(
            owner_child_after.steps[1].id,
            format!("delegation-{}", foreign_child.id)
        );

        let (parent_wi_case, _) = db
            .create_session(
                &json!({ "projectId": project_a.id, "role": "worker", "provider": "claude" }),
                crate::UsageInitiatorKind::Owner,
            )
            .expect("parent wi case");
        let (foreign_other, _) = db
            .create_session(
                &json!({ "projectId": project_b.id, "role": "worker", "provider": "codex" }),
                crate::UsageInitiatorKind::Owner,
            )
            .expect("foreign other");
        add_work_item(
            &db,
            &parent_wi_case.id,
            &project_a.id,
            &format!("child:{}", foreign_other.id),
            1,
            "숨김 작업",
            None,
            "in_progress",
        );
        add_work_item(
            &db,
            &parent_wi_case.id,
            &project_a.id,
            "wi-public",
            2,
            "공개 작업",
            None,
            "open",
        );

        let scoped_wi_get = db
            .get_session_flow(&parent_wi_case.id, true, Some(scope))
            .expect("scoped wi get");
        assert!(!scoped_wi_get.editable);
        assert_eq!(scoped_wi_get.steps.len(), 1);
        assert_eq!(scoped_wi_get.steps[0].id, "wi-public");

        let err_wi = db
            .set_session_flow(&parent_wi_case.id, &[], Some(scope))
            .expect_err("must reject overriding hidden derived work item flow");
        assert!(matches!(
            err_wi,
            DbError::Forbidden {
                code: "flow_contains_out_of_scope_steps",
                ..
            }
        ));
        let owner_wi_after = db
            .get_session_flow(&parent_wi_case.id, true, None)
            .expect("owner wi after");
        assert_eq!(owner_wi_after.steps.len(), 2);
        assert_eq!(
            owner_wi_after.steps[0].id,
            format!("child:{}", foreign_other.id)
        );
    }

    #[test]
    fn scoped_flow_blocks_unicode_whitespace_and_control_char_foreign_collisions() {
        let make_step = |id: &str, label: &str| SessionFlowStep {
            id: id.to_string(),
            label: label.to_string(),
            status: SessionFlowStepStatus::Pending,
            owner_kind: SessionFlowOwnerKind::Provider,
            owner_name: "codex".to_string(),
            provider_id: Some("codex".to_string()),
        };
        let manual = SessionFlowStep {
            id: "step-safe".to_string(),
            label: "안전 단계".to_string(),
            status: SessionFlowStepStatus::Active,
            owner_kind: SessionFlowOwnerKind::Human,
            owner_name: "나".to_string(),
            provider_id: None,
        };

        for foreign_blank_id in ["\u{3000}", "\u{00A0}", "\u{0007}"] {
            let db = open_db();
            let project_a = db
                .create_project(&json!({ "name": "UniA", "path": "/tmp/uni-a" }))
                .expect("project a")
                .0;
            let project_b = db
                .create_project(&json!({ "name": "UniB", "path": "/tmp/uni-b" }))
                .expect("project b")
                .0;
            let (parent, _) = db
                .create_session(
                    &json!({ "projectId": project_a.id, "role": "worker", "provider": "claude" }),
                    crate::UsageInitiatorKind::Owner,
                )
                .expect("parent");
            db.create_session(
                &json!({ "id": foreign_blank_id, "projectId": project_b.id, "role": "worker", "provider": "codex" }),
                crate::UsageInitiatorKind::Owner,
            )
            .expect("foreign invisible session");
            db.create_session(
                &json!({ "id": "-2", "projectId": project_a.id, "role": "worker", "provider": "codex" }),
                crate::UsageInitiatorKind::Owner,
            )
            .expect("allowed dash two session");

            let colliding = vec![
                make_step("delegation--2", "충돌 위임"),
                make_step("child:-2", "충돌 자식"),
                make_step("delegation- -2", "공백 충돌 위임"),
            ];
            db.handle()
                .with_conn(|conn| {
                    let mut rows = colliding.clone();
                    rows.push(manual.clone());
                    let json_str = serde_json::to_string(&rows)?;
                    conn.execute(
                        "INSERT INTO session_flows (session_id, steps_json)
                         VALUES (?1, ?2)
                         ON CONFLICT(session_id) DO UPDATE SET steps_json = excluded.steps_json",
                        rusqlite::params![&parent.id, &json_str],
                    )?;
                    Ok(())
                })
                .expect("seed raw colliding steps");

            let scope = std::slice::from_ref(&project_a.id);
            let scoped_get = db
                .get_session_flow(&parent.id, true, Some(scope))
                .expect("scoped get");
            assert!(!scoped_get.editable, "foreign={foreign_blank_id:?}");
            assert_eq!(scoped_get.steps, vec![manual.clone()]);

            db.set_session_flow(&parent.id, &[], None)
                .expect("owner clear");

            for step in &colliding {
                let err = db
                    .set_session_flow(&parent.id, std::slice::from_ref(step), Some(scope))
                    .expect_err("must reject unicode/control colliding dedup step");
                assert!(
                    matches!(
                        err,
                        DbError::Forbidden {
                            code: "flow_step_out_of_scope",
                            ..
                        }
                    ),
                    "foreign={foreign_blank_id:?} step='{}' err={err:?}",
                    step.id
                );
            }
        }

        for foreign_mid_id in ["foo\u{3000}bar", "foo\u{0007}bar"] {
            let db = open_db();
            let project_a = db
                .create_project(&json!({ "name": "MidA", "path": "/tmp/mid-a" }))
                .expect("project a")
                .0;
            let project_b = db
                .create_project(&json!({ "name": "MidB", "path": "/tmp/mid-b" }))
                .expect("project b")
                .0;
            let (parent, _) = db
                .create_session(
                    &json!({ "projectId": project_a.id, "role": "worker", "provider": "claude" }),
                    crate::UsageInitiatorKind::Owner,
                )
                .expect("parent");
            db.create_session(
                &json!({ "id": foreign_mid_id, "projectId": project_b.id, "role": "worker", "provider": "codex" }),
                crate::UsageInitiatorKind::Owner,
            )
            .expect("foreign mid invisible session");
            db.create_session(
                &json!({ "id": "foo bar", "projectId": project_a.id, "role": "worker", "provider": "codex" }),
                crate::UsageInitiatorKind::Owner,
            )
            .expect("allowed normalized session");

            let colliding = vec![
                make_step("delegation-foo bar", "중간 충돌 위임"),
                make_step("child:foo bar", "중간 충돌 자식"),
            ];
            db.handle()
                .with_conn(|conn| {
                    let mut rows = colliding.clone();
                    rows.push(manual.clone());
                    let json_str = serde_json::to_string(&rows)?;
                    conn.execute(
                        "INSERT INTO session_flows (session_id, steps_json)
                         VALUES (?1, ?2)
                         ON CONFLICT(session_id) DO UPDATE SET steps_json = excluded.steps_json",
                        rusqlite::params![&parent.id, &json_str],
                    )?;
                    Ok(())
                })
                .expect("seed raw mid colliding steps");

            let scope = std::slice::from_ref(&project_a.id);
            let scoped_get = db
                .get_session_flow(&parent.id, true, Some(scope))
                .expect("scoped get");
            assert!(!scoped_get.editable, "foreign={foreign_mid_id:?}");
            assert_eq!(scoped_get.steps, vec![manual.clone()]);

            db.set_session_flow(&parent.id, &[], None)
                .expect("owner clear");

            for step in &colliding {
                let err = db
                    .set_session_flow(&parent.id, std::slice::from_ref(step), Some(scope))
                    .expect_err("must reject mid unicode/control collision");
                assert!(
                    matches!(
                        err,
                        DbError::Forbidden {
                            code: "flow_step_out_of_scope",
                            ..
                        }
                    ),
                    "foreign={foreign_mid_id:?} step='{}' err={err:?}",
                    step.id
                );
            }
        }
    }

    #[test]
    fn scoped_flow_allows_dash_two_when_no_blank_foreign_session_exists() {
        let db = open_db();
        let project_a = db
            .create_project(&json!({ "name": "DashOkA", "path": "/tmp/dash-ok-a" }))
            .expect("project a")
            .0;
        let project_b = db
            .create_project(&json!({ "name": "DashOkB", "path": "/tmp/dash-ok-b" }))
            .expect("project b")
            .0;
        let (parent, _) = db
            .create_session(
                &json!({ "projectId": project_a.id, "role": "worker", "provider": "claude" }),
                crate::UsageInitiatorKind::Owner,
            )
            .expect("parent");
        db.create_session(
            &json!({ "id": "normal-foreign", "projectId": project_b.id, "role": "worker", "provider": "codex" }),
            crate::UsageInitiatorKind::Owner,
        )
        .expect("normal foreign");
        db.create_session(
            &json!({ "id": "-2", "projectId": project_a.id, "role": "worker", "provider": "codex" }),
            crate::UsageInitiatorKind::Owner,
        )
        .expect("allowed dash two");

        let allowed_steps = vec![
            SessionFlowStep {
                id: "delegation--2".to_string(),
                label: "허용 위임".to_string(),
                status: SessionFlowStepStatus::Pending,
                owner_kind: SessionFlowOwnerKind::Provider,
                owner_name: "codex".to_string(),
                provider_id: Some("codex".to_string()),
            },
            SessionFlowStep {
                id: "child:-2".to_string(),
                label: "허용 자식".to_string(),
                status: SessionFlowStepStatus::Active,
                owner_kind: SessionFlowOwnerKind::Provider,
                owner_name: "codex".to_string(),
                provider_id: Some("codex".to_string()),
            },
        ];
        let scope = std::slice::from_ref(&project_a.id);
        let (saved, _) = db
            .set_session_flow(&parent.id, &allowed_steps, Some(scope))
            .expect("dash two allowed when no blank foreign exists");
        assert!(saved.editable);
        assert_eq!(saved.steps, allowed_steps);

        let loaded = db
            .get_session_flow(&parent.id, true, Some(scope))
            .expect("scoped get dash two");
        assert!(loaded.editable);
        assert_eq!(loaded.steps, allowed_steps);
    }

    #[test]
    fn scoped_flow_allows_distinct_64_char_boundary_ids_and_blocks_real_truncation_collisions() {
        let db = open_db();
        let project_a = db
            .create_project(&json!({ "name": "BoundA", "path": "/tmp/bound-a" }))
            .expect("project a")
            .0;
        let project_b = db
            .create_project(&json!({ "name": "BoundB", "path": "/tmp/bound-b" }))
            .expect("project b")
            .0;
        let (parent, _) = db
            .create_session(
                &json!({ "projectId": project_a.id, "role": "worker", "provider": "claude" }),
                crate::UsageInitiatorKind::Owner,
            )
            .expect("parent");
        let p_deleg = "a".repeat(52);
        let p_child = "a".repeat(57);
        let p_deleg_trunc = "a".repeat(53);
        let p_child_trunc = "a".repeat(58);
        let allowed_deleg_space = format!(" {p_deleg}");
        let allowed_child_space = format!(" {p_child}");
        let foreign_deleg_64 = format!("{p_deleg}b");
        let foreign_child_64 = format!("{p_child}b");
        let foreign_deleg_trunc = format!("{p_deleg_trunc}b");
        let foreign_child_trunc = format!("{p_child_trunc}b");

        for sid in [
            allowed_deleg_space.as_str(),
            p_deleg.as_str(),
            allowed_child_space.as_str(),
            p_child.as_str(),
        ] {
            db.create_session(
                &json!({ "id": sid, "projectId": project_a.id, "role": "worker", "provider": "codex" }),
                crate::UsageInitiatorKind::Owner,
            )
            .expect("allowed boundary session");
        }
        for sid in [
            foreign_deleg_64.as_str(),
            foreign_child_64.as_str(),
            foreign_deleg_trunc.as_str(),
            foreign_child_trunc.as_str(),
        ] {
            db.create_session(
                &json!({ "id": sid, "projectId": project_b.id, "role": "worker", "provider": "codex" }),
                crate::UsageInitiatorKind::Owner,
            )
            .expect("foreign boundary session");
        }

        let make_step = |id: String, label: &str| SessionFlowStep {
            id,
            label: label.to_string(),
            status: SessionFlowStepStatus::Pending,
            owner_kind: SessionFlowOwnerKind::Provider,
            owner_name: "codex".to_string(),
            provider_id: Some("codex".to_string()),
        };
        let allowed_steps = vec![
            make_step(
                format!("delegation-{allowed_deleg_space}"),
                "허용 공백 위임",
            ),
            make_step(format!("delegation-{p_deleg}"), "허용 63자 위임"),
            make_step(format!("child:{allowed_child_space}"), "허용 공백 자식"),
            make_step(format!("child:{p_child}"), "허용 63자 자식"),
        ];
        let scope = std::slice::from_ref(&project_a.id);
        let (saved, _) = db
            .set_session_flow(&parent.id, &allowed_steps, Some(scope))
            .expect("distinct 64-char boundary ids must be allowed");
        assert!(saved.editable);
        assert_eq!(saved.steps, allowed_steps);

        let loaded = db
            .get_session_flow(&parent.id, true, Some(scope))
            .expect("scoped get distinct boundary ids");
        assert!(loaded.editable);
        assert_eq!(loaded.steps, allowed_steps);

        let blocked_steps = vec![
            make_step(format!("delegation-{p_deleg_trunc}"), "절단 위임"),
            make_step(format!("delegation-{}-2", "a".repeat(51)), "중복 절단 위임"),
            make_step(format!("child:{p_child_trunc}"), "절단 자식"),
            make_step(format!("child:{}-2", "a".repeat(56)), "중복 절단 자식"),
        ];
        let manual = make_step("step-safe".to_string(), "안전 단계");
        db.handle()
            .with_conn(|conn| {
                let mut rows = blocked_steps.clone();
                rows.push(manual.clone());
                conn.execute(
                    "INSERT INTO session_flows (session_id, steps_json)
                     VALUES (?1, ?2)
                     ON CONFLICT(session_id) DO UPDATE SET steps_json = excluded.steps_json",
                    rusqlite::params![&parent.id, &serde_json::to_string(&rows)?],
                )?;
                Ok(())
            })
            .expect("seed truncation collisions");

        let scoped_blocked = db
            .get_session_flow(&parent.id, true, Some(scope))
            .expect("scoped get truncation collisions");
        assert!(!scoped_blocked.editable);
        assert_eq!(scoped_blocked.steps, vec![manual]);

        db.set_session_flow(&parent.id, &[], None)
            .expect("owner clear");
        for step in &blocked_steps {
            let err = db
                .set_session_flow(&parent.id, std::slice::from_ref(step), Some(scope))
                .expect_err("must block real truncation collision");
            assert!(
                matches!(
                    err,
                    DbError::Forbidden {
                        code: "flow_step_out_of_scope",
                        ..
                    }
                ),
                "step '{}' unexpected err: {err:?}",
                step.id
            );
        }
    }
}
