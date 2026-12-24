use super::*;

fn chat(server: &str, id: &str) -> Origin {
    Origin {
        server: Arc::from(server),
        chat: Chat::Existing(Arc::from(id)),
    }
}

#[test]
fn a_moved_chat_points_at_its_newest_chat_on_its_own_computer_only() {
    let mut chats = MovedChats::default();
    chats.record(chat("mac", "A"), "B");
    assert_eq!(chats.target(&chat("mac", "A")), Some("B"));
    assert_eq!(chats.target(&chat("studio", "A")), None);
    assert_eq!(chats.target(&chat("mac", "B")), None);
    chats.record(chat("mac", "A"), "C");
    assert_eq!(chats.target(&chat("mac", "A")), Some("C"));
    chats.forget(&chat("mac", "A"));
    assert_eq!(chats.target(&chat("mac", "A")), None);
}

#[test]
fn a_chain_of_moves_is_followed_and_a_loop_ends() {
    let mut chats = MovedChats::default();
    let mac: Arc<str> = Arc::from("mac");
    assert!(!chats.leads(&mac, "A", "B"));
    chats.record(chat("mac", "A"), "B");
    chats.record(chat("mac", "B"), "C");
    assert!(chats.leads(&mac, "A", "B"));
    assert!(chats.leads(&mac, "A", "C"));
    assert!(!chats.leads(&mac, "B", "A"));
    assert!(!chats.leads(&Arc::from("studio"), "A", "C"));
    chats.record(chat("mac", "C"), "A");
    assert!(chats.leads(&mac, "A", "C"));
    assert!(!chats.leads(&mac, "A", "D"));
}

#[test]
fn a_link_waits_for_its_own_computer_and_goes_quiet_when_the_chat_leaves_the_list() {
    let mut chats = MovedChats::default();
    let mac: Arc<str> = Arc::from("mac");
    let studio: Arc<str> = Arc::from("studio");
    chats.record(chat("mac", "A"), "B");
    assert!(chats.awaits(&mac, "B") && !chats.awaits(&studio, "B"));
    assert_eq!(chats.reachable(&chat("mac", "A")), Some("B"));
    chats.list(Some(&studio), ["B"].into_iter());
    assert!(chats.awaits(&mac, "B"));
    chats.list(Some(&mac), ["A", "B"].into_iter());
    assert!(!chats.awaits(&mac, "B"));
    assert_eq!(chats.reachable(&chat("mac", "A")), Some("B"));
    chats.list(Some(&mac), ["A"].into_iter());
    assert!(!chats.awaits(&mac, "B"));
    assert_eq!(chats.reachable(&chat("mac", "A")), None);
    chats.list(Some(&mac), ["A", "B"].into_iter());
    assert_eq!(chats.reachable(&chat("mac", "A")), Some("B"));
    chats.record(chat("mac", "C"), "B");
    assert!(!chats.awaits(&mac, "B"));
    chats.list(Some(&mac), ["A"].into_iter());
    chats.list(Some(&studio), ["B", "E"].into_iter());
    assert_eq!(chats.reachable(&chat("mac", "A")), None);
    chats.record(chat("mac", "D"), "E");
    assert!(chats.awaits(&mac, "E"));
}

#[test]
fn a_chat_the_server_holds_but_the_list_hides_is_not_waited_for() {
    let mut chats = MovedChats::default();
    let mac: Arc<str> = Arc::from("mac");
    chats.record(chat("mac", "A"), "B");
    chats.settle(&Arc::from("studio"), ["B"].into_iter());
    assert!(chats.awaits(&mac, "B"));
    chats.settle(&mac, ["A", "B"].into_iter());
    chats.list(Some(&mac), ["A"].into_iter());
    assert!(!chats.awaits(&mac, "B"));
    assert_eq!(chats.reachable(&chat("mac", "A")), None);
}
