use super::{reassigned_after_approval, saved_captions, typed_value};
use crate::ui_components::nara::NaraDisplayLang;
use serde_json::json;

#[test]
fn each_button_sends_the_name_the_server_reads() {
    for (action, typed, field) in [
        ("link", "acme/app#12", "issueRef"),
        ("link", "https://github.com/acme/app/pull/3", "prUrl"),
        ("merge", "other-draft", "sourceId"),
        ("reassign", "core", "ownerRepo"),
        ("tracking", "민지", "assignedBy"),
        ("evaluate-reopen", "abcdef1234", "recurrenceSha"),
        ("approve", "acme/app", "targetRepo"),
    ] {
        assert_eq!(
            typed_value(
                action,
                &format!(" {typed} "),
                "this-draft",
                NaraDisplayLang::Ko
            ),
            Ok(Some((field, typed.to_string()))),
            "{action}"
        );
    }
    for action in ["approve", "publish", "evaluate-reopen", "split"] {
        assert_eq!(
            typed_value(action, "  ", "this-draft", NaraDisplayLang::Ko),
            Ok(None),
            "{action}"
        );
    }
    assert_eq!(
        typed_value("publish", "acme/app", "this-draft", NaraDisplayLang::Ko),
        Ok(None)
    );
}

#[test]
fn a_button_without_its_value_sends_nothing() {
    for (action, typed) in [
        ("link", ""),
        ("link", "12"),
        ("merge", ""),
        ("merge", "this-draft"),
        ("reassign", ""),
        ("reassign", "민지"),
        ("tracking", ""),
    ] {
        assert!(
            typed_value(action, typed, "this-draft", NaraDisplayLang::Ko).is_err(),
            "{action} {typed:?}"
        );
    }
}

#[test]
fn an_assignee_the_server_would_cut_is_not_sent() {
    assert!(
        typed_value(
            "tracking",
            &"가".repeat(80),
            "this-draft",
            NaraDisplayLang::Ko
        )
        .is_ok()
    );
    assert!(
        typed_value(
            "tracking",
            &"가".repeat(81),
            "this-draft",
            NaraDisplayLang::Ko
        )
        .is_err()
    );
}

#[test]
fn a_new_owner_after_the_approval_needs_a_new_approval() {
    for (actions, again) in [
        (vec!["report", "approve"], false),
        (vec!["reassign", "approve"], false),
        (vec!["approve", "reassign"], true),
        (vec!["approve", "reassign", "approve"], false),
        (vec![], false),
    ] {
        let history: Vec<_> = actions
            .iter()
            .map(|action| json!({ "action": action }))
            .collect();
        assert_eq!(
            reassigned_after_approval(&json!({ "history": history })),
            again,
            "{actions:?}"
        );
    }
}

#[test]
fn a_draft_with_nothing_saved_shows_no_extra_words() {
    let fresh = json!({
        "linked_issue": null,
        "aliases": [],
        "tracking": {
            "assigned": false,
            "assignedBy": null,
            "pullRequest": { "url": null },
            "lastReopenDecision": null
        }
    });
    assert!(saved_captions(&fresh, NaraDisplayLang::Ko).is_empty());
}
