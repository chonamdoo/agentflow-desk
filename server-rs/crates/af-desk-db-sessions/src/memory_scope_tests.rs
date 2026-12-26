use crate::memory_scope::*;

fn note<'a>(
    bot_id: &'a str,
    note_id: &'a str,
    title: &'a str,
    body: &'a str,
    source_ref: Option<&'a str>,
    scope_ref: Option<&'a str>,
) -> MemoryNoteCandidate<'a> {
    MemoryNoteCandidate {
        bot_id,
        note_id,
        rev: 1,
        title,
        body,
        body_sha256: "0000000000000000000000000000000000000000000000000000000000000000",
        provenance: "owner",
        source_ref,
        scope_ref,
    }
}

#[test]
fn managed_block_dedups_global_while_preserving_personal_and_separate_configs() {
    let global_text = "GLOBAL54\n\nPayment\ntimeout: 30s\nretry: 3";
    let global_unit = prior_unit(
        MemorySourceKind::GlobalInstructions,
        MemorySubject::Global,
        None,
        global_text,
    )
    .expect("global unit");
    let mut deduper = StructuredMemoryDeduper::new(&[global_unit]);

    let mixed = format!("{CLI_SYNC_MANAGED_START}\n{global_text}\n{CLI_SYNC_MANAGED_END}\n\nOWN54");
    let prepared = deduper
        .prepare_note(&note("bot-b", "n-mix", "Personal", &mixed, None, None))
        .expect("personal segment survives");
    assert_eq!(prepared.body, "OWN54");
    assert!(!prepared.body.contains("GLOBAL54"));
    assert!(!prepared.body.contains("agentflow-desk:managed:"));
    deduper.accept_note(&prepared);

    let notif = deduper
        .prepare_note(&note(
            "bot-b",
            "n-notif",
            "Notification",
            "timeout: 30s",
            None,
            None,
        ))
        .expect("separate Notification config must be preserved");
    assert_eq!(notif.title, "Notification");
    assert_eq!(notif.body, "timeout: 30s");
    deduper.accept_note(&notif);

    let json_body = "```\n{\n  \"config\": {\n    \"enabled\": true\n  }\n}\n```";
    let json_note = deduper
        .prepare_note(&note(
            "bot-b",
            "n-json",
            "Config JSON",
            json_body,
            None,
            None,
        ))
        .expect("fenced JSON must be preserved verbatim");
    assert_eq!(json_note.body, json_body);
    deduper.accept_note(&json_note);

    assert!(
        deduper
            .prepare_note(&note(
                "bot-b",
                "n-global-copy",
                "Imported Global",
                "GLOBAL54\r\n\r\nPayment  \r\ntimeout: 30s\r\nretry: 3\r\n",
                Some("global:instructions"),
                None,
            ))
            .is_none()
    );
}

#[test]
fn matching_instruction_text_keeps_independent_notes_but_not_instruction_copies() {
    let body = "timeout: 30s";
    let global = prior_unit(
        MemorySourceKind::GlobalInstructions,
        MemorySubject::Global,
        None,
        body,
    )
    .unwrap();
    let mut deduper = StructuredMemoryDeduper::new(&[global]);
    for (id, title, source) in [
        ("n1", "Notification", None),
        ("n2", "Payment", None),
        ("n3", "Import", Some("import:other")),
    ] {
        let candidate = note("bot-b", id, title, body, source, Some("project"));
        let prepared = deduper.prepare_note(&candidate).expect("independent note");
        assert_eq!(prepared.body, body);
        deduper.accept_note(&prepared);
        assert!(deduper.prepare_note(&candidate).is_none());
    }
    let copy = note(
        "bot-b",
        "n4",
        "Copy",
        body,
        Some("global:instructions"),
        Some("project"),
    );
    assert!(deduper.prepare_note(&copy).is_none());
    let managed = format!("{CLI_SYNC_MANAGED_START}\n{body}\n{CLI_SYNC_MANAGED_END}");
    assert!(
        deduper
            .prepare_note(&note("bot-b", "n5", "Managed", &managed, None, None))
            .is_none()
    );
}

#[test]
fn structured_identity_dedups_by_source_subject_scope_and_version() {
    let mut deduper = StructuredMemoryDeduper::default();

    let first = deduper
        .prepare_note(&note(
            "bot-b",
            "n1",
            "Title One",
            "SHARED_REF_BODY",
            Some("import:doc-a"),
            Some("proj-alpha"),
        ))
        .expect("first imported ref accepted");
    deduper.accept_note(&first);

    assert!(
        deduper
            .prepare_note(&note(
                "bot-b",
                "n2",
                "Different Title",
                "SHARED_REF_BODY  \r\n",
                Some("import:doc-a"),
                Some("proj-alpha"),
            ))
            .is_none()
    );

    let diff_version = deduper
        .prepare_note(&note(
            "bot-b",
            "n3",
            "Title Two",
            "SHARED_REF_BODY_V2",
            Some("import:doc-a"),
            Some("proj-alpha"),
        ))
        .expect("different version accepted");
    assert_eq!(diff_version.body, "SHARED_REF_BODY_V2");

    let diff_scope = deduper
        .prepare_note(&note(
            "bot-b",
            "n4",
            "Title One",
            "SHARED_REF_BODY",
            Some("import:doc-a"),
            Some("proj-beta"),
        ))
        .expect("different scope accepted");
    assert_eq!(diff_scope.body, "SHARED_REF_BODY");

    let diff_subject = deduper
        .prepare_note(&note(
            "bot-c",
            "n5",
            "Title One",
            "SHARED_REF_BODY",
            Some("import:doc-a"),
            Some("proj-alpha"),
        ))
        .expect("different subject accepted");
    assert_eq!(diff_subject.body, "SHARED_REF_BODY");
}

#[test]
fn nested_and_inline_markers_are_stripped_without_losing_allowed_text() {
    let mut deduper = StructuredMemoryDeduper::default();

    let marker_title = deduper
        .prepare_note(&note(
            "bot-b",
            "n-title",
            LEGACY_AGENT_FLOW_START,
            "TITLE54",
            None,
            None,
        ))
        .expect("marker-only title keeps body");
    assert_eq!(marker_title.title, "");
    assert_eq!(marker_title.body, "TITLE54");
    deduper.accept_note(&marker_title);

    let smuggled = "<!-- agentflow-desk:managed:<!-- agent-flow:start -->start -->NESTED54<!-- agent-flow:end -->";
    let nested = deduper
        .prepare_note(&note(
            "bot-b",
            "n-nested",
            "Rule <!-- agentflow-desk:managed:end -->",
            smuggled,
            None,
            None,
        ))
        .expect("nested marker stripped");
    assert_eq!(nested.title, "Rule");
    assert_eq!(nested.body, "NESTED54");
    assert!(!nested.body.contains("agentflow-desk:managed"));
    assert!(!nested.body.contains("agent-flow:"));
    deduper.accept_note(&nested);

    let wrapped_own = format!("{LEGACY_AGENT_FLOW_START}\nOWN54\n{LEGACY_AGENT_FLOW_END}");
    let first_own = deduper
        .prepare_note(&note("bot-b", "n-own-1", "Mine", &wrapped_own, None, None))
        .expect("own wrapped note kept without markers");
    assert_eq!(first_own.body, "OWN54");
    deduper.accept_note(&first_own);

    let dup_own = format!("{CLI_SYNC_MANAGED_START}\nOWN54\n{CLI_SYNC_MANAGED_END}");
    assert!(
        deduper
            .prepare_note(&note("bot-b", "n-own-2", "Copy", &dup_own, None, None))
            .is_none()
    );
}

#[test]
fn note_copied_from_a_delivered_project_root_file_is_not_sent_twice() {
    for (source, source_ref) in [
        (MemorySourceKind::ProjectAgentsMd, "AGENTS.md"),
        (MemorySourceKind::ProjectClaudeMd, "CLAUDE.md"),
        (MemorySourceKind::ProjectGeminiMd, "GEMINI.md"),
    ] {
        let mut deduper = StructuredMemoryDeduper::default();
        deduper
            .dedup_instruction_document(
                "ROOT RULE",
                source,
                MemorySubject::Project("proj-alpha".to_string()),
                Some("proj-alpha".to_string()),
            )
            .expect("root file kept");
        let copied = note(
            "bot-a",
            "n-root",
            "Root file",
            "ROOT RULE",
            Some(source_ref),
            Some("proj-alpha"),
        );
        assert!(deduper.prepare_note(&copied).is_none(), "{source_ref}");
    }
}

#[test]
fn dedup_instruction_document_preserves_project_config_and_dedups_managed_global() {
    let mut deduper = StructuredMemoryDeduper::default();
    let global = deduper
        .dedup_instruction_document(
            "GLOBAL54\n\nPayment\ntimeout: 30s\nretry: 3",
            MemorySourceKind::GlobalInstructions,
            MemorySubject::Global,
            None,
        )
        .expect("global kept");
    assert!(global.contains("GLOBAL54"));

    let project_doc = format!(
        "{CLI_SYNC_MANAGED_START}\nGLOBAL54\n\nPayment\ntimeout: 30s\nretry: 3\n{CLI_SYNC_MANAGED_END}\n\nNotification\ntimeout: 30s"
    );
    let project = deduper
        .dedup_instruction_document(
            &project_doc,
            MemorySourceKind::ProjectInstructions,
            MemorySubject::Project("proj-alpha".to_string()),
            Some("proj-alpha".to_string()),
        )
        .expect("project kept without global duplication");
    assert_eq!(project, "Notification\ntimeout: 30s");
}
