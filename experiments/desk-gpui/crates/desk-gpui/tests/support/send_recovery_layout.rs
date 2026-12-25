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
                let box_b = map["thread-composer-card"];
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
                assert!(
                    px_f(card.left()) - px_f(box_b.left()) >= 14.0 - EPS
                        && right_of(box_b) - right_of(card) >= 14.0 - EPS
                        && px_f(card.top()) - px_f(box_b.top()) >= 12.0 - EPS,
                    "recovery card inset violation: box={box_b:?} card={card:?}"
                );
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
    measure_earlier_draft_pill_insets(window, cx);
}

fn measure_earlier_draft_pill_insets(window: &mut Window, cx: &mut App) {
    for theme in [ThemeMode::Light, ThemeMode::Dark] {
        for (width, height) in [(360.0, 640.0), (640.0, 718.0), (960.0, 760.0)] {
            let probe = new_probe();
            let pane = cx.new(|cx| {
                let mut pane = ThreadPane::new(
                    cx,
                    Arc::new(|_| {}),
                    Arc::new(|| panic!("unexpected interrupt")),
                    Arc::new(|| panic!("unexpected stop")),
                );
                pane.set_send_connection(1, Arc::from("layout"));
                pane.begin_new_task_draft(Some("proj-1".into()));
                pane.new_task_project_name = Some("agentflow-desk".into());
                pane.theme_mode = theme;
                pane.layout_probe = Some(probe.clone());
                pane
            });

            probe.lock().unwrap().clear();
            let _outer_empty = prepaint_entity_in_window(pane.clone(), width, height, window, cx);
            let (empty_hints_left, empty_input_left) = {
                let map = probe.lock().unwrap();
                let box_b = map["thread-composer-card"];
                let input_b = map["thread-composer-input"];
                let hints_b = map["thread-composer-hints"];
                let send_b = map["thread-send-btn"];
                assert!(!map.contains_key("thread-earlier-draft-pill"));
                let empty_top = px_f(input_b.top()) - px_f(box_b.top());
                let empty_bottom = bottom_of(box_b) - bottom_of(send_b);
                let empty_left = px_f(hints_b.left()) - px_f(box_b.left());
                let empty_input_left = px_f(input_b.left()) - px_f(box_b.left());
                let empty_right = right_of(box_b) - right_of(send_b);
                println!(
                    "draft_pill_absent {theme:?} width={width} box=({:.1},{:.1},{:.1}x{:.1}) input_top_inset={empty_top:.1} input_left_inset={empty_input_left:.1} hints_left_inset={empty_left:.1} send_right_inset={empty_right:.1} send_bottom_inset={empty_bottom:.1}",
                    px_f(box_b.left()),
                    px_f(box_b.top()),
                    px_f(box_b.size.width),
                    px_f(box_b.size.height),
                );
                (empty_left, empty_input_left)
            };

            pane.update(cx, |view, _| {
                view.composer.replace_text_in_range(None, "이전 초안 내용");
                view.begin_new_task_draft(Some("proj-1".into()));
                view.new_task_project_name = Some("agentflow-desk".into());
            });

            probe.lock().unwrap().clear();
            let _outer_with_pill =
                prepaint_entity_in_window(pane.clone(), width, height, window, cx);
            {
                let map = probe.lock().unwrap();
                let box_b = map["thread-composer-card"];
                let pill_b = map["thread-earlier-draft-pill"];
                let input_b = map["thread-composer-input"];
                let hints_b = map["thread-composer-hints"];
                let send_b = map["thread-send-btn"];

                let pill_left_inset = px_f(pill_b.left()) - px_f(box_b.left());
                let pill_top_inset = px_f(pill_b.top()) - px_f(box_b.top());
                let pill_right_clearance = right_of(box_b) - right_of(pill_b);
                let hints_left_inset = px_f(hints_b.left()) - px_f(box_b.left());
                let input_left_inset = px_f(input_b.left()) - px_f(box_b.left());
                let send_bottom_inset = bottom_of(box_b) - bottom_of(send_b);
                let draft_to_input_gap = px_f(input_b.top()) - bottom_of(pill_b);

                println!(
                    "draft_pill_present {theme:?} width={width} box=({:.1},{:.1},{:.1}x{:.1}) pill=({:.1},{:.1},{:.1}x{:.1}) pill_left_inset={pill_left_inset:.1} pill_top_inset={pill_top_inset:.1} hints_left_inset={hints_left_inset:.1} input_left_inset={input_left_inset:.1} send_bottom_inset={send_bottom_inset:.1} draft_to_input_gap={draft_to_input_gap:.1} pill_right_clearance={pill_right_clearance:.1}",
                    px_f(box_b.left()),
                    px_f(box_b.top()),
                    px_f(box_b.size.width),
                    px_f(box_b.size.height),
                    px_f(pill_b.left()),
                    px_f(pill_b.top()),
                    px_f(pill_b.size.width),
                    px_f(pill_b.size.height),
                );

                assert!(
                    (hints_left_inset - empty_hints_left).abs() <= EPS,
                    "bottom toolbar left inset drifted: {empty_hints_left:.1}px -> {hints_left_inset:.1}px"
                );
                assert!(
                    (input_left_inset - empty_input_left).abs() <= EPS,
                    "textarea left inset drifted: {empty_input_left:.1}px -> {input_left_inset:.1}px"
                );
                assert!(
                    pill_left_inset >= 14.0 - EPS,
                    "draft pill left inset too small: {pill_left_inset:.1}px (expected >= 14.0px)"
                );
                assert!(
                    (pill_left_inset - hints_left_inset).abs() <= 1.5,
                    "draft pill left inset ({pill_left_inset:.1}px) must align with bottom toolbar ({hints_left_inset:.1}px)"
                );
                assert!(
                    pill_top_inset >= 12.0 - EPS,
                    "draft pill top inset too small: {pill_top_inset:.1}px (expected >= 12.0px)"
                );
                assert!(
                    (pill_top_inset - send_bottom_inset).abs() <= 1.5,
                    "composer top ({pill_top_inset:.1}px) and bottom ({send_bottom_inset:.1}px) insets must be symmetric within 1.5px"
                );
                assert!(
                    draft_to_input_gap >= 8.0 - EPS,
                    "gap between draft pill and textarea too small: {draft_to_input_gap:.1}px"
                );
                assert!(
                    pill_right_clearance >= 14.0 - EPS,
                    "draft pill right clearance too small: {pill_right_clearance:.1}px"
                );
                assert!(
                    bottom_of(pill_b) <= px_f(input_b.top()) + EPS,
                    "draft pill overlaps textarea"
                );
            }
            pane.update(cx, |view, _| {
                view.composer
                    .replace_text_in_range(None, "두 번째 이전 초안");
                view.begin_new_task_draft(Some("proj-1".into()));
                view.composer
                    .replace_text_in_range(None, "세 번째 이전 초안");
                view.begin_new_task_draft(Some("proj-1".into()));
                view.new_task_project_name = Some("agentflow-desk".into());
            });
            probe.lock().unwrap().clear();
            let _outer_multi = prepaint_entity_in_window(pane, width, height, window, cx);
            {
                let map = probe.lock().unwrap();
                let box_b = map["thread-composer-card"];
                let row_b = map["thread-earlier-draft-row"];
                let input_b = map["thread-composer-input"];
                let pills = [
                    map["thread-earlier-draft-pill-0"],
                    map["thread-earlier-draft-pill-1"],
                    map["thread-earlier-draft-pill-2"],
                ];
                assert!(
                    right_of(row_b) <= right_of(box_b) - 14.0 + EPS
                        && bottom_of(row_b) <= px_f(input_b.top()) - 8.0 + EPS,
                    "multi-draft row clipped or overlapped: box={box_b:?} row={row_b:?} input={input_b:?}"
                );
                for (idx, pill) in pills.iter().enumerate() {
                    assert!(
                        px_f(pill.size.width) >= 60.0 && px_f(pill.size.height) >= 18.0,
                        "multi-draft pill {idx} crushed: {pill:?}"
                    );
                    assert!(
                        px_f(pill.left()) >= px_f(box_b.left()) + 14.0 - EPS
                            && right_of(*pill) <= right_of(box_b) - 14.0 + EPS
                            && px_f(pill.top()) >= px_f(box_b.top()) + 12.0 - EPS
                            && bottom_of(*pill) <= px_f(input_b.top()) - 8.0 + EPS,
                        "multi-draft pill {idx} out of bounds: box={box_b:?} pill={pill:?} input={input_b:?}"
                    );
                    for prev in &pills[..idx] {
                        assert!(
                            right_of(*pill) <= px_f(prev.left()) + EPS
                                || right_of(*prev) <= px_f(pill.left()) + EPS
                                || bottom_of(*pill) <= px_f(prev.top()) + EPS
                                || bottom_of(*prev) <= px_f(pill.top()) + EPS,
                            "multi-draft pill {idx} overlaps earlier pill: {pill:?} vs {prev:?}"
                        );
                    }
                }
                if width <= 360.0 {
                    assert!(
                        px_f(pills[2].top()) > px_f(pills[0].top()) + EPS,
                        "expected 3 draft pills to wrap at 360px: p0={:?} p2={:?}",
                        pills[0],
                        pills[2]
                    );
                }
            }
        }
    }
}
