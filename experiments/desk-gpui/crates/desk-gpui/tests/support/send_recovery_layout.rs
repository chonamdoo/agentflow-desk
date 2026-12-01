use super::*;
use crate::composer::{ComposerAttachment, ComposerAttachmentKind};
use crate::thread_pane::chat_send::SendFailure;

pub(super) fn measure(window: &mut Window, cx: &mut App) {
    for theme in [ThemeMode::Light, ThemeMode::Dark] {
        for (width, height) in [
            (360.0, 640.0),
            (384.0, 618.0),
            (640.0, 718.0),
            (780.0, 640.0),
        ] {
            for count in [0, 1, 6, 24] {
                let submitted = Arc::new(Mutex::new(None));
                let captured = Arc::clone(&submitted);
                let probe = new_probe();
                let pane = cx.new(|cx| {
                    let mut pane = ThreadPane::new(
                        cx,
                        Arc::new(move |request| {
                            assert!(captured.lock().unwrap().replace(request).is_none());
                        }),
                        Arc::new(|| panic!("unexpected interrupt")),
                        Arc::new(|| panic!("unexpected stop")),
                    );
                    pane.set_send_connection(1, Arc::from("layout"));
                    pane.begin_session_load("origin");
                    pane.displayed_session_id = Some("origin".into());
                    pane.session_status = "idle".into();
                    pane.theme_mode = theme;
                    pane.layout_probe = Some(probe.clone());
                    pane.composer
                        .replace_text_in_range(None, "이 파일들의 변경 사항을 확인해 주세요.");
                    for index in 0..count {
                        let name = format!(
                            "{index}-{}.txt",
                            "첨부파일이름이긴경우에도보내기버튼을가리지않습니다".repeat(3)
                        );
                        pane.pending_attachments.push(ComposerAttachment {
                            path: name.clone().into(),
                            name,
                            size_bytes: 17,
                            kind: ComposerAttachmentKind::File,
                            media_type: "text/plain".into(),
                        });
                    }
                    pane.trigger_send(cx);
                    let request = submitted
                        .lock()
                        .unwrap()
                        .take()
                        .expect("the clicked destination is captured synchronously");
                    pane.composer
                        .replace_text_in_range(None, "새로 작성 중인 내용");
                    pane.begin_session_load("other");
                    pane.displayed_session_id = Some("other".into());
                    pane.session_status = "idle".into();
                    pane.composer
                        .replace_text_in_range(None, "다른 대화의 초안");
                    pane.finish_send(
                        request.id,
                        Err(SendFailure::Rejected(
                            "메시지를 받지 못했어요. 첨부 파일을 확인한 뒤 다시 보내세요.".into(),
                        )),
                        cx,
                    );
                    assert_eq!(pane.composer.text(), "다른 대화의 초안");
                    pane
                });
                prepaint_entity_in_window(pane.clone(), width, height, window, cx);
                assert!(
                    !probe.lock().unwrap().contains_key("thread-recovery-row"),
                    "A의 실패가 B에 표시됨"
                );
                pane.update(cx, |view, _| {
                    view.begin_session_load("origin");
                    view.displayed_session_id = Some("origin".into());
                    view.session_status = "idle".into();
                    assert_eq!(view.composer.text(), "새로 작성 중인 내용");
                });
                probe.lock().unwrap().clear();
                let outer = prepaint_entity_in_window(pane, width, height, window, cx);
                let map = probe.lock().unwrap();
                let card = map["thread-recovery-row"];
                let send = map["thread-send-btn"];
                let mut parts = vec![
                    map["thread-recovery-reason"],
                    map["thread-recovery-message"],
                    map["thread-recovery-action"],
                ];
                if count > 0 {
                    parts.push(map["thread-recovery-file"]);
                }
                assert!(px_f(card.size.width) >= 120.0 && px_f(card.size.height) > 0.0);
                assert!(card.top() >= outer.top() && right_of(card) <= right_of(outer) + EPS);
                assert!(send.size.width > px(0.0) && send.size.height > px(0.0));
                assert!(
                    bottom_of(card) <= px_f(send.top()) + EPS
                        && bottom_of(send) <= bottom_of(outer) + EPS
                );
                for (index, part) in parts.iter().enumerate() {
                    assert!(
                        px_f(part.size.width) >= 28.0 && px_f(part.size.height) >= 12.0,
                        "crushed: {part:?}"
                    );
                    assert!(
                        px_f(part.left()) >= px_f(card.left()) - EPS
                            && right_of(*part) <= right_of(card) + EPS
                    );
                    assert!(
                        px_f(part.top()) >= px_f(card.top()) - EPS
                            && bottom_of(*part) <= bottom_of(card) + EPS
                    );
                    for other in &parts[..index] {
                        assert!(
                            right_of(*part) <= px_f(other.left()) + EPS
                                || right_of(*other) <= px_f(part.left()) + EPS
                                || bottom_of(*part) <= px_f(other.top()) + EPS
                                || bottom_of(*other) <= px_f(part.top()) + EPS,
                            "overlap: {part:?} with {other:?}"
                        );
                    }
                }
                println!(
                    "send_recovery {theme:?} width={width} files={count} card_w={:.1} card_h={:.1} send_bottom={:.1} view_bottom={:.1}",
                    px_f(card.size.width),
                    px_f(card.size.height),
                    bottom_of(send),
                    bottom_of(outer)
                );
            }
        }
    }
}
