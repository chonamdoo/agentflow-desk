use super::{saved_captions, sends_summary, typed_value};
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
            typed_value(action, &format!(" {typed} "), "this-draft"),
            Ok(Some((field, typed.to_string()))),
            "{action}"
        );
    }
    for action in ["approve", "publish", "evaluate-reopen", "split"] {
        assert_eq!(
            typed_value(action, "  ", "this-draft"),
            Ok(None),
            "{action}"
        );
    }
    assert_eq!(typed_value("publish", "acme/app", "this-draft"), Ok(None));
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
            typed_value(action, typed, "this-draft").is_err(),
            "{action} {typed:?}"
        );
    }
}

#[test]
fn an_approval_does_not_change_the_words_it_approves() {
    assert!(!sends_summary("approve"));
    assert!(!sends_summary("publish"));
    assert!(sends_summary("report"));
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
    assert!(saved_captions(&fresh).is_empty());
}
