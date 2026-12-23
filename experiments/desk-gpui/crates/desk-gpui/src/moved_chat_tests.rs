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
